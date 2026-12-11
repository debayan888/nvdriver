#!/usr/bin/env python3
"""Check NVKV golden vectors against NVIDIA's supplied public source tree.

Uses the actual inline encoders and native decoder in a temporary C oracle.
Only platform memory/logging adapters are supplied locally. No reference source
or headers are copied into the driver repository.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "src/nvidia/tests/fixtures/nvkv-source-vectors.txt"

ADAPTERS = r'''
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "nvmisc.h"
#include "nvstatus.h"
#define NVKV_ASSERT(x) assert(x)
#define NV_ASSERT_OR_RETURN(x, status) do { if (!(x)) return (status); } while (0)
#define NV_PRINTF(...) ((void)0)
static inline void portMemCopy(void *d, size_t cap, const void *s, size_t n) {
    assert(n <= cap); if (n) memcpy(d,s,n);
}
#define portMemSet memset
static inline size_t portStringLengthSafe(const char *s, size_t max) {
    size_t n=0; while(n<max && s[n]) n++; return n;
}
'''

MAIN = r'''
static void hex(const void *ptr, size_t n) {
    const unsigned char *b=ptr; for(size_t i=0;i<n;i++) printf("%02x",b[i]);
}
static NvBool event(const NvU64 index, const NvU64 key, const NVKVValue *v, void *ctx) {
    (void)ctx;
    unsigned width = v->valueType == NVKV_VALUE_TYPE_U8 ? 1 :
                     v->valueType == NVKV_VALUE_TYPE_U32 ? 4 : 8;
    printf("%llx:%llx:%u:",(unsigned long long)index,(unsigned long long)key,width);
    const void *p = width==1 ? (const void*)v->valueData.pU8 :
                    width==4 ? (const void*)v->valueData.pU32 : (const void*)v->valueData.pU64;
    hex(p, (size_t)width*v->valueCount); printf(";"); return NV_TRUE;
}
int main(void) {
    unsigned one=1; assert(*(unsigned char*)&one==1);
    for(unsigned mode=0;mode<6;mode++) {
        unsigned start=mode>=3 ? 0 : 1;
        unsigned last=mode==0 ? 1 : mode<3 ? 4 : 17;
        for(unsigned count=start;count<=last;count++) {
            NvU64 out[64], values[32]; NvU32 a32[32]; NvU8 a8[32];
            memset(out,0xa5,sizeof(out));
            for(unsigned i=0;i<32;i++) {
                values[i]=0x1020304050607080ULL + i*0x0101010101010101ULL;
                a32[i]=(NvU32)values[i]; a8[i]=(NvU8)values[i];
            }
            NVKVContext c=nvkvBegin(out,0,64);
            switch(mode) {
                case 0: nvkvSetImm32(&c,0xfff,0xffff,a32[0]); break;
                case 1:
                    if(count==1) nvkvSetImm32(&c,0xfff,0xffff,a32[0]);
                    else if(count==2) nvkvSetSeq32_2U(&c,0xfff,0xffff,a32[0],a32[1],count);
                    else nvkvSetSeq32_4U(&c,0xfff,0xffff,a32[0],a32[1],a32[2],count==3 ? 0 : a32[3],count);
                    break;
                case 2:
                    if(count==1) nvkvSetSeq64_1U(&c,0xfff,0xffff,values[0]);
                    else if(count==2) nvkvSetSeq64_2U(&c,0xfff,0xffff,values[0],values[1]);
                    else if(count==3) nvkvSetSeq64_3U(&c,0xfff,0xffff,values[0],values[1],values[2]);
                    else nvkvSetSeq64_4U(&c,0xfff,0xffff,values[0],values[1],values[2],values[3]);
                    break;
                case 3: nvkvSetArray8(&c,0xfff,0xffff,a8,count); break;
                case 4: nvkvSetArray32(&c,0xfff,0xffff,a32,count); break;
                case 5: nvkvSetArray64(&c,0xfff,0xffff,values,count); break;
            }
            NvU64 words=nvkvEnd(&c);
            printf("%u|65535|4095|%u|",mode,count);
            for(unsigned i=0;i<count;i++) printf("%016llx",(unsigned long long)values[i]);
            printf("|"); hex(out,(size_t)words*8); printf("|");
            assert(nvkvDecode(event,out,(NvU32)words,NULL)==NV_OK);
            printf("\n");
        }
    }
    return 0;
}
'''


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    parser.add_argument("--write-vectors", action="store_true")
    args = parser.parse_args()
    header = args.open_gpu_root / "src/nvidia/inc/libraries/nvkv/nvkv.h"
    decoder = args.open_gpu_root / "src/nvidia/src/libraries/nvkv/nvkv.c"
    source_hashes = {
        "header_sha256": hashlib.sha256(header.read_bytes()).hexdigest(),
        "decoder_sha256": hashlib.sha256(decoder.read_bytes()).hexdigest(),
    }
    # Includes for platform assertion/memory/logging adapters are supplied
    # above; the actual codec functions/macros remain unchanged.
    strip_includes = lambda s: re.sub(r'^\s*#include[^\n]*$', '', s, flags=re.M)
    source = ADAPTERS + strip_includes(header.read_text()) + strip_includes(decoder.read_text()) + MAIN
    with tempfile.TemporaryDirectory(prefix="nvwin-nvkv-reference-") as directory:
        temp = Path(directory)
        (temp / "oracle.c").write_text(source)
        includes = args.open_gpu_root / "src/common/sdk/nvidia/inc"
        subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", f"-I{includes}", str(temp / "oracle.c"), "-o", str(temp / "oracle")], check=True)
        output = subprocess.check_output([str(temp / "oracle")], text=True)
    expected = "".join(f"# {name}={value}\n" for name, value in source_hashes.items()) + output
    if args.write_vectors:
        FIXTURE.parent.mkdir(parents=True, exist_ok=True)
        FIXTURE.write_text(expected)
    if not FIXTURE.is_file() or FIXTURE.read_text() != expected:
        raise SystemExit("NVKV fixture differs from reference source; inspect the difference before regenerating.")
    print(json.dumps({"passed": True, "vectors": len(output.splitlines()), **source_hashes}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
