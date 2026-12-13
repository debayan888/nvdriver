#!/usr/bin/env python3
"""Compile public NVIDIA layout/geometry code externally and compare Ada handoffs.

The top-down geometry and FRTS completion blocks are extracted from public
source. Platform calls are replaced by explicit scalar inputs; heap policy,
register reads, memory ownership, firmware execution and Windows are not tested.
No reference headers or C driver code are added to the repository.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
# Rust/native names and scalar widths; compiler offsets are compared, not assumed.
FIELDS = [
    ("magic", "magic", 64), ("revision", "revision", 64),
    ("sysmem_addr_of_radix3_elf", "sysmemAddrOfRadix3Elf", 64), ("size_of_radix3_elf", "sizeOfRadix3Elf", 64),
    ("sysmem_addr_of_bootloader", "sysmemAddrOfBootloader", 64), ("size_of_bootloader", "sizeOfBootloader", 64),
    ("bootloader_code_offset", "bootloaderCodeOffset", 64), ("bootloader_data_offset", "bootloaderDataOffset", 64),
    ("bootloader_manifest_offset", "bootloaderManifestOffset", 64), ("sysmem_addr_of_signature", "sysmemAddrOfSignature", 64),
    ("size_of_signature", "sizeOfSignature", 64), ("gsp_fw_rsvd_start", "gspFwRsvdStart", 64),
    ("non_wpr_heap_offset", "nonWprHeapOffset", 64), ("non_wpr_heap_size", "nonWprHeapSize", 64),
    ("gsp_fw_wpr_start", "gspFwWprStart", 64), ("gsp_fw_heap_offset", "gspFwHeapOffset", 64),
    ("gsp_fw_heap_size", "gspFwHeapSize", 64), ("gsp_fw_offset", "gspFwOffset", 64),
    ("boot_bin_offset", "bootBinOffset", 64), ("frts_offset", "frtsOffset", 64), ("frts_size", "frtsSize", 64),
    ("gsp_fw_wpr_end", "gspFwWprEnd", 64), ("fb_size", "fbSize", 64),
    ("vga_workspace_offset", "vgaWorkspaceOffset", 64), ("vga_workspace_size", "vgaWorkspaceSize", 64),
    ("boot_count", "bootCount", 64),
    *((f"partition_rpc_padding[{n}]", f"partitionRpcPadding[{n}]", 32) for n in range(4)),
    ("sysmem_addr_of_crash_report", "sysmemAddrOfCrashReportQueue", 64),
    ("size_of_crash_report", "sizeOfCrashReportQueue", 32), ("ls_ucode_version", "lsUcodeVersion", 32),
    ("gsp_fw_heap_vf_partition_count", "gspFwHeapVfPartitionCount", 8), ("flags", "flags", 8),
    ("paging_config", "pagingConfig", 16), ("pmu_reserved_size", "pmuReservedSize", 32), ("verified", "verified", 64),
]


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def compile_oracle(ogkm: Path, temp: Path, cc: str) -> dict:
    source = ogkm / "src/nvidia/src/kernel/gpu/gsp/arch/turing/kernel_gsp_tu102.c"
    header = ogkm / "src/nvidia/arch/nvalloc/common/inc/gsp/gsp_fw_wpr_meta.h"
    sriov = ogkm / "src/nvidia/interface/nv_sriov_defines.h"
    public = source.read_text()
    function = public[public.index("kgspPopulateWprMeta_TU102\n"):]
    start = function.index("    if (gpuFuseSupportsDisplay_HAL")
    end_marker = "    pWprMeta->gspFwRsvdStart = pWprMeta->nonWprHeapOffset;"
    end = function.index(end_marker, start) + len(end_marker)
    geometry = function[start:end]
    partition_macros = []
    for name in ("MAX_PARTITIONS_WITH_GFID_1VM", "MAX_PARTITIONS_WITH_GFID_32VM"):
        match = re.search(r"^#define\s+" + name + r"\s+\((\d+)\)", sriov.read_text(), re.M)
        if not match:
            raise ValueError(f"reference constant not found: {name}")
        partition_macros.append(f"#define {name} ({match[1]})")
    c = r'''
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef uint64_t NvU64;
typedef uint32_t NvU32;
typedef uint16_t NvU16;
typedef uint8_t NvU8;
typedef int NvBool;
#define NV_ALIGN_DOWN64(x,a) ((x)&~((NvU64)(a)-1))
#define NV_ALIGN_UP64(x,a) (((x)+(NvU64)(a)-1)&~((NvU64)(a)-1))
#define NV_MIN(x,y) ((x)<(y)?(x):(y))
#define DRF_SIZE(x) (1ULL<<20)
#define WPR_ALIGNMENT (1ULL<<17)
#define NV_ASSERT_OK_OR_RETURN(x) do { if ((x)!=0) return 2; } while (0)
static NvU64 value[23];
typedef struct { int bVgpuGspPluginOffloadEnabled; } Gpu;
typedef struct { NvU64 gspRmBootUcodeSize; int bVgpuGspSingleVmMode; } Gsp;
typedef struct { NvU64 imageSize; } Firmware;
static int gpuFuseSupportsDisplay_HAL(Gpu *g) { (void)g; return (int)value[1]; }
static int kdispGetVgaWorkspaceBase(Gpu *g,void *d,NvU64 *v) { (void)g;(void)d;*v=value[2];return 1; }
static int memmgrReadMmuLock_HAL(Gpu *g,void *m,NvBool *valid,NvU64 *lo,NvU64 *hi) { (void)g;(void)m;*valid=(int)value[3];*lo=value[4];*hi=value[4];return 0; }
static NvU64 kgspGetWprEndMargin(Gpu *g,Gsp *s) { (void)g;(void)s;return value[5]; }
static NvU64 kgspGetFrtsSize(Gpu *g,Gsp *s) { (void)g;(void)s;return value[6]; }
static NvU64 kgspGetNonWprHeapSize(Gpu *g,Gsp *s) { (void)g;(void)s;return value[7]; }
static NvU64 kgspGetFwHeapSize(Gpu *g,Gsp *s,NvU64 before,NvU64 after) { (void)g;(void)s;(void)before;(void)after;return value[8]; }
'''
    c += '#include ' + json.dumps(str(header)) + '\n' + '\n'.join(partition_macros)
    c += '\nint main(int argc,char **argv) {\nGspFwWprMeta storage={0},*pWprMeta=&storage;\n'
    c += 'if(argc==2 && strcmp(argv[1],"--layout")==0) {\n'
    c += 'printf("%zu\\n%zu\\n",sizeof(GspFwWprMeta),_Alignof(GspFwWprMeta));\n'
    for _, native, _ in FIELDS:
        c += f'printf("%zu\\n",offsetof(GspFwWprMeta,{native}));\n'
    c += 'return 0; }\nif(argc==2 && strcmp(argv[1],"--pattern")==0) {\n'
    rust_pattern = []
    for index, (rust, native, bits) in enumerate(FIELDS):
        value = {64: 0x1122334400000000, 32: 0xa1000000, 16: 0xb100, 8: 0x80}[bits] + index
        c += f'pWprMeta->{native}=0x{value:x}ULL;\n'
        rust_pattern.append(f'm.{rust}=0x{value:x};')
    c += 'return fwrite(pWprMeta,sizeof(*pWprMeta),1,stdout)==1?0:3; }\n'
    c += 'if(argc!=24) return 4;\nfor(int i=0;i<23;i++) value[i]=strtoull(argv[i+1],NULL,10);\n'
    c += '''Gpu gpu={(int)(value[11]!=0)},*pGpu=&gpu;
Gsp gsp={value[10],(int)(value[11]==1)},*pKernelGsp=&gsp;
Firmware fw={value[9]},*pGspFw=&fw;
void *pKernelDisplay=NULL,*pMemoryManager=NULL;
NvU64 vbiosReservedOffset,mmuLockLo,mmuLockHi; NvBool bIsMmuLockValid;
pWprMeta->fbSize=value[0];
'''
    c += geometry
    c += '''
pWprMeta->sysmemAddrOfRadix3Elf=value[14];
pWprMeta->sysmemAddrOfBootloader=value[15];
pWprMeta->sysmemAddrOfSignature=value[16];
pWprMeta->sizeOfSignature=value[17];
pWprMeta->sysmemAddrOfCrashReportQueue=value[18];
pWprMeta->sizeOfCrashReportQueue=(NvU32)value[19];
pWprMeta->bootloaderCodeOffset=value[20];
pWprMeta->bootloaderDataOffset=value[21];
pWprMeta->bootloaderManifestOffset=value[22];
pWprMeta->flags=(NvU8)value[12];pWprMeta->pagingConfig=(NvU16)value[13];
pWprMeta->magic=GSP_FW_WPR_META_MAGIC;pWprMeta->revision=GSP_FW_WPR_META_REVISION;
return fwrite(pWprMeta,sizeof(*pWprMeta),1,stdout)==1?0:3;
}
'''
    (temp / "oracle.c").write_text(c)
    subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror", str(temp / "oracle.c"), "-o", str(temp / "oracle")], check=True)
    rust = 'use windows_port::gpu::gsp_boot::GspFwWprMeta;\npub fn facts()->Vec<usize>{vec![std::mem::size_of::<GspFwWprMeta>(),std::mem::align_of::<GspFwWprMeta>(),\n'
    for name, _, _ in FIELDS:
        array = re.fullmatch(r"(\w+)\[(\d+)\]", name)
        expression = f'std::mem::offset_of!(GspFwWprMeta,{array[1]})+{int(array[2])*4}' if array else f'std::mem::offset_of!(GspFwWprMeta,{name})'
        rust += expression + ',\n'
    rust += ']}\npub fn pattern()->Vec<u8>{let mut m=GspFwWprMeta::zeroed();\n' + '\n'.join(rust_pattern)
    rust += '\nlet mut bytes=vec![0;256];m.write_le_bytes(&mut bytes).unwrap();bytes}\n'
    (temp / "src/native_layout.rs").write_text(rust)
    return {"native_source_sha256": {str(path.relative_to(ogkm)): digest(path) for path in (source, header, sriov)},
            "extracted_geometry_sha256": hashlib.sha256(geometry.encode()).hexdigest(),
            "oracle_boundary": "actual top-down geometry block; platform values and post-layout scalar assignments supplied by harness"}


def compile_frts(ogkm: Path, temp: Path, cc: str) -> dict:
    """Compile only the public post-execution FRTS block against mocked reads."""
    source = ogkm / "src/nvidia/src/kernel/gpu/vbios/arch/turing/kern_vbios_tu102.c"
    sdk = ogkm / "src/common/sdk/nvidia/inc"
    hw = ogkm / "src/common/inc/swref/published/turing/tu102"
    public = source.read_text()
    execute = public[public.index("kvbiosExecuteFwsecCmd_TU102\n"):]
    block = execute[execute.index("        NvU32 data;"):execute.index("    else if (pPreparedCmd->cmd")]
    block = block.rstrip().removesuffix("}")
    macros = "\n".join(re.search(r"^#define\s+" + key + r"\s+.*$", public, re.M)[0]
                       for key in ("NV_VBIOS_FWSECLIC_SCRATCH_INDEX_0E",
                                   "NV_VBIOS_FWSECLIC_FRTS_ERR_CODE",
                                   "NV_VBIOS_FWSECLIC_FRTS_ERR_CODE_NONE"))
    c = r"""
#include <stdio.h>
#include "nvstatus.h"
#include "nvmisc.h"
#include "dev_bus.h"
#include "dev_fb.h"
_Static_assert(DRF_MASK(NV_PFB_PRI_MMU_WPR2_ADDR_LO_VAL)==0x0fffffff, "LO width");
_Static_assert(DRF_SHIFT(NV_PFB_PRI_MMU_WPR2_ADDR_LO_VAL)==4, "LO shift");
_Static_assert(NV_PFB_PRI_MMU_WPR2_ADDR_LO_ALIGNMENT==12, "page size");
#define GPU_REG_RD32(g,r) (printf("%x ",(unsigned)(r)),words[index++])
#define NV_PRINTF(...) ((void)0)
""" + macros + r"""
int main(void) {
    struct {unsigned long long frtsOffset;} cmd,*pPreparedCmd=&cmd;
    unsigned words[3];
    while (scanf("%llu%u%u%u",&cmd.frtsOffset,words,words+1,words+2)==4) {
        unsigned index=0;
        NV_STATUS status=NV_OK;
""" + block + r"""
out:
        printf("%d\n",status==NV_OK);
    }
}
"""
    (temp / "frts.c").write_text(c)
    subprocess.run([cc,"-std=c11","-I",sdk,"-I",hw,temp/"frts.c","-o",temp/"frts"],check=True)
    return {str(p.relative_to(ogkm)):digest(p) for p in (source, hw/"dev_fb.h",hw/"dev_bus.h",sdk/"nvmisc.h")}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-root", type=Path, required=True)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    parser.add_argument("--cc", default="cc")
    args = parser.parse_args()
    linux, ogkm = args.linux_root.resolve(), args.open_gpu_root.resolve()
    if ogkm.is_relative_to(ROOT):
        raise ValueError("public reference headers must remain external")
    settings = os.environ.copy()
    settings["RUSTUP_TOOLCHAIN"] = "1.100.1"
    settings["CARGO_TARGET_DIR"] = str(ROOT / "target/ada-wpr-parity")
    settings.pop("RUSTFLAGS", None)
    settings.pop("CARGO_ENCODED_RUSTFLAGS", None)
    with tempfile.TemporaryDirectory(prefix="nvwin-ada-wpr-") as directory:
        temp = Path(directory)
        if temp.resolve().is_relative_to(ROOT):
            raise ValueError("temporary reference probes must remain external; change TMPDIR")
        (temp / "src").mkdir()
        metadata = compile_oracle(ogkm, temp, args.cc)
        metadata["frts_reference_sha256"] = compile_frts(ogkm, temp, args.cc)
        deps = []
        for alias, name, path in [("linux_ref", "nv-rs-core", linux / "src/nvidia"), ("windows_port", "nv-win-core", ROOT / "src/nvidia")]:
            deps.append(f'{alias}={{package="{name}",path={json.dumps(str(path))}}}')
        (temp / "Cargo.toml").write_text('[package]\nname="ada-wpr-parity"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n' + '\n'.join(deps) + '\n')
        for source, target in [("tools/ada_wpr_parity.rs", "main.rs"), ("src/nvidia/tests/support/gsp_elf.rs", "fixture.rs"), ("src/nvidia/tests/support/boot_artifacts.rs", "boot_fixture.rs")]:
            shutil.copyfile(ROOT / source, temp / "src" / target)
        result = subprocess.run(["cargo", "run", "--offline", "--quiet", "--", str(temp / "oracle")], cwd=temp, env=settings, capture_output=True, text=True)
        if result.returncode:
            raise SystemExit(result.stdout + result.stderr)
        report = json.loads(result.stdout)
    report.update(metadata)
    report["linux_head"] = subprocess.check_output(["git", "-C", str(linux), "rev-parse", "HEAD"], text=True).strip()
    report["linux_source_sha256"] = digest(linux / "src/nvidia/src/gpu/gsp_boot.rs")
    report["source_sha256"] = {name: digest(ROOT / name) for name in ("src/nvidia/src/gpu.rs", "src/nvidia/src/gpu/ada_hs_role.rs", "src/nvidia/src/gpu/falcon_reset.rs", "src/nvidia/src/gpu/fwsec.rs", "src/nvidia/src/gpu/ada_wpr.rs", "src/nvidia/src/gpu/gsp_boot.rs", "src/nvidia/src/gpu/gsp_payload.rs", "src/nvidia/src/gpu/boot_artifacts.rs", "src/nvidia/tests/ada_wpr_preparation.rs", "src/nvidia/tests/support/gsp_elf.rs", "src/nvidia/tests/support/boot_artifacts.rs", "tools/ada_wpr_parity.rs", "tools/check_ada_wpr.py")}
    report["hardware_execution"] = "unrun; no register programming or firmware execution"
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
