"""Compare Ada GSP release admission with pinned public ELF helpers on generated data."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import subprocess
import tempfile

from check_falcon_reset import function

ROOT = Path(__file__).resolve().parents[1]
VERSION = b'620.85.02'
NAMES = [b'.fwimage', b'.fwversion', b'.fwsignature_ad10x', b'.shstrtab']
PRELUDE = r'''
#include <stdio.h>
#include <string.h>
#include "nvstatus.h"
typedef int OBJGPU, KernelGsp;
#define portStringLength strlen
#define portStringCompare strncmp
#define portSafeAddU64(a,b,c) (!__builtin_add_overflow((NvU64)(a),(NvU64)(b),(c)))
#define portSafeMulU64(a,b,c) (!__builtin_mul_overflow((NvU64)(a),(NvU64)(b),(c)))
#define NV_CHECK_OR_RETURN(level,c,s) do {if (!(c)) return s;} while(0)
#define NV_CHECK_OK_OR_RETURN(level,c) do {NV_STATUS rc=(c);if(rc!=NV_OK)return rc;}while(0)
#define NV_PRINTF(...) ((void)0)
'''
MAIN = r'''
int main(void) {
    _Alignas(8) unsigned char data[2048];
    unsigned len;
    while (fread(&len,4,1,stdin)==1) {
        if (len>sizeof data || fread(data,1,len,stdin)!=len) return 1;
        const void *v=NULL;
        NvU64 n=0;
        NV_STATUS rc=_kgspFwContainerVerifyVersion(NULL,NULL,data,len,"test");
        if(rc==NV_OK)rc=_kgspFwContainerGetSection(NULL,NULL,data,len,GSP_VERSION_SECTION_NAME,&v,&n);
        /* The subsequent container caller separately requires termination. */
        printf("%d\n",rc==NV_OK && n>0 && ((const char*)v)[n-1]==0);
    }
}
'''
RUST = '''
use nv_win_core::gpu::{chip_arch::ArchFamily,gsp_image::GspElfImage};
use std::io::Read;
fn main() {
    let mut data=Vec::new();
    std::io::stdin().read_to_end(&mut data).unwrap();
    let mut rest=&data[..];
    while !rest.is_empty(){
        let len=u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        let result=GspElfImage::parse_for_release(&rest[4..4+len],ArchFamily::Ada,false,"620.85.02");
        println!("{}",u8::from(result.is_ok()));
        rest=&rest[4+len..];
    }
}
'''


def container(version, duplicate=None):
    strings = b'\0' + b'\0'.join(NAMES) + b'\0'
    data = bytearray(64)
    data[:6] = b'\x7fELF\x02\x01'
    headers = [bytes(64)]
    for name, section in zip(NAMES, [b'image', version, b'sig', strings]):
        headers.append(struct.pack('<II16xQQ24x', strings.index(name), 1, len(data), len(section)))
        data.extend(section)
    if duplicate is not None:
        headers.append(headers[duplicate])
    data.extend(bytes(-len(data) % 8))
    struct.pack_into('<Q', data, 40, len(data))
    struct.pack_into('<HHH', data, 58, 64, len(headers), 4)
    return bytes(data) + b''.join(headers)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--open-gpu-root', required=True, type=Path)
    ref = parser.parse_args().open_gpu_root.resolve()
    source = ref/'src/nvidia/src/kernel/gpu/gsp/kernel_gsp.c'
    header = ref/'src/common/uproc/os/common/include/libelf.h'
    generated = ref/'src/nvidia/generated/g_kernel_gsp_nvoc.h'
    sdk = ref/'src/common/sdk/nvidia/inc'
    reference = source.read_text()
    c = PRELUDE + '#define NV_VERSION_STRING "620.85.02"\n'
    c += re.search(r'^#define GSP_VERSION_SECTION_NAME .*$', generated.read_text(), re.M)[0]+'\n'
    for name in ['LibosElf64Header', 'LibosElf64SectionHeader']:
        c += re.search(r'typedef struct\s*\{[^{}]*\}\s*'+name+';', header.read_text())[0]+'\n'
    for name in ['_kgspFwContainerGetSection', '_kgspFwContainerVerifyVersion']:
        c += function(reference[reference.index('static NV_STATUS\n'+name+'\n'):], name)+'\n'
    valid = VERSION+b'\0'
    versions = {valid[:i] for i in range(len(valid)+1)}
    versions.update(valid+bytes(n) for n in range(1,65))
    for index in range(len(valid)):
        versions.update(valid[:index]+bytes([b])+valid[index+1:] for b in range(256))
    rows = [container(v) for v in sorted(versions)]
    rows.extend(container(valid, i) for i in range(1,4))
    inputs = b''.join(struct.pack('<I',len(row))+row for row in rows)
    with tempfile.TemporaryDirectory() as directory:
        tmp=Path(directory)
        (tmp/'ref.c').write_text(c+MAIN)
        subprocess.run(['cc','-std=c11','-fno-strict-aliasing','-I',sdk,tmp/'ref.c','-o',tmp/'ref'],check=True)
        expected=subprocess.check_output([tmp/'ref'],input=inputs).splitlines()
        (tmp/'src').mkdir()
        (tmp/'src/main.rs').write_text(RUST)
        (tmp/'Cargo.toml').write_text('[package]\nname="release-check"\nversion="0.0.0"\nedition="2024"\n[dependencies]\nnv-win-core={path='+json.dumps(str(ROOT/'src/nvidia'))+'}\n')
        actual=subprocess.check_output(['cargo','run','--quiet','--offline','--manifest-path',tmp/'Cargo.toml'],input=inputs).splitlines()
    if (len(expected)!=len(rows) or actual[:-3]!=expected[:-3] or expected[-3:]!=[b'1']*3
            or actual[-3:]!=[b'0']*3 or actual.count(b'1')!=1 or actual[sorted(versions).index(valid)]!=b'1'):
        raise ValueError('Unexpected public/Rust container decision')
    files=['tools/check_gsp_release.py','tools/check_falcon_reset.py','src/nvidia/src/gpu/gsp_image.rs',
           'src/nvidia/src/gpu/ada_artifacts.rs','src/nvidia/tests/ada_artifact_bundle.rs','kernel-wddm/src/firmware.rs']
    print(json.dumps(dict(passed=True,matching_release_decisions=len(versions),strict_duplicate_rejections=3,
        scope='Generated well-bounded ELF containers, compiled public lookup and version helper, caller termination check, synthetic expected release. No authentication or device execution.',
        source_sha256={f:digest(ROOT/f) for f in files},
        reference_sha256={str(f.relative_to(ref)):digest(f) for f in (source,header,generated,sdk/'nvstatus.h')}),indent=2))


if __name__=='__main__':
    main()
