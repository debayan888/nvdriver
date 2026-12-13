"""Compare full Ada argument pages to the external public NVIDIA setup function."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GPU = "src/nvidia/src/kernel/gpu/gsp/kernel_gsp.c"
HEADER = "src/common/uproc/os/common/include/libos_init_args.h"
OOM = "src/nvidia/inc/kernel/diagnostics/gsp_oom_report.h"
REGISTRY = "src/nvidia/interface/nvrm_registry.h"
TAGS = "src/nvidia/arch/nvalloc/common/inc/nv-firmware-chip-family-select.h"

# Only the external implementation and header define the table and its writes.
# Provide synthetic GPU-visible descriptor addresses, release sizes and flags.
MOCK = r"""
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef uint64_t NvU64, RmPhysAddr;
typedef uint32_t NvU32;
typedef uint8_t NvU8, NvBool;
typedef void OBJGPU;
#include "libos_init_args.h"
typedef struct {NvU64 addr,size;} Desc;
typedef struct {Desc *pTaskLogDescriptor,*pTaskLogRadix3Descriptor;NvU64 id8;} RM_LIBOS_LOG_MEM;
typedef struct {
 LibosMemoryRegionInitArgument *pLibosInitArgumentsCached;
 RM_LIBOS_LOG_MEM rmLibosLogMem[8];
 Desc *pGspArgumentsDescriptor,*pOomReportMemDesc;
 NvBool bGspLoggingEnabled;
} KernelGsp;
#define kgspGetLogCount(g) 8
#define memdescGetPhysAddr(d,a,b) ((d)->addr)
#define memdescGetPhysAddrsForGpu(d,g,a,b,c,n,out) (*(out)=(d)->addr)
#define memdescGetSize(d) ((d)->size)
#define portMemSet memset
#define portAtomicMemoryFenceFull() ((void)0)
"""

MAIN = r"""
int main(void) {
 _Static_assert(sizeof(LibosMemoryRegionInitArgument)==32,"entry size");
 _Static_assert(LIBOS_MEMORY_REGION_INIT_ARGUMENTS_MAX==4096,"page size");
 LibosMemoryRegionInitArgument table[128];
 for(unsigned n=0;n<256;n++){
    KernelGsp g={0};
    NvU64 base=0x100000000ULL+(NvU64)n*0x2000000;
    Desc d[8],pt[8],rm={base+0x900000,4096},oom={base+0xa00000,GSP_OOM_REPORT_BUFFER_SIZE};
    g.pLibosInitArgumentsCached=table;
    g.bGspLoggingEnabled=n&1;
    g.pGspArgumentsDescriptor=&rm;
    g.pOomReportMemDesc=(n&2)?&oom:NULL;
    for(unsigned i=0;i<8;i++){
        NvU64 a=base+(i+1)*0x100000;
        pt[i]=(Desc){a,12288};
        d[i]=(Desc){a+(radix[i]?12288:0),sizes[i]};
        g.rmLibosLogMem[i]=(RM_LIBOS_LOG_MEM){&d[i],radix[i]?&pt[i]:NULL,_kgspGenerateInitArgId(tags[i])};
    }
    memset(table,0xa5,sizeof(table));
    kgspSetupLibosInitArgs_IMPL(NULL,&g);
    if(fwrite(table,1,sizeof(table),stdout)!=sizeof(table))return 1;
 }
}
"""
RUST = """
use nv_win_core::gpu::{ada_libos::*,gsp_boot::PageRun};
use std::io::Write;
fn main(){
 let mut stdout=std::io::stdout().lock();
 for n in 0..256u64 {
    let base=0x100000000+n*0x2000000;
    let logs=std::array::from_fn(|i|PageRun::new(base+(i as u64+1)*0x100000,LOGS[i].allocation_bytes() as u64));
    let p=AdaLibos::new(PageRun::new(base,4096),logs,PageRun::new(base+0x900000,4096),
        (n&2!=0).then_some(PageRun::new(base+0xa00000,OOM_BYTES as u64))).unwrap();
    let mut page=[0xa5;PAGE];
    p.write_table(n&1!=0,&mut page).unwrap();
    stdout.write_all(&page).unwrap();
 }
}
"""


def hashes(root, names):
    return {name: hashlib.sha256((root/name).read_bytes()).hexdigest() for name in names}


def reference(root):
    src = (root/GPU).read_text()
    def extract(name):
        start = src.index("\n"+name+"(") if name.startswith("_") else src.index("\n"+name+"\n")
        return src[start:src.index("\n}", start)+2]+"\n"

    defines = []
    for line in (root/OOM).read_text().splitlines():
        if re.match(r"#define GSP_OOM_REPORT_(BUFFER_SIZE|INIT_ARG_ID)\s", line):
            defines.append(line)
    registry = (root/REGISTRY).read_text()
    for task in ("INIT", "INTR", "RM", "MNOC"):
        # Last definition is the release branch.
        value = re.findall(r"#define NV_REG_STR_RM_GSP_LOG_BUFFER_SIZE_TASK_"+task+
                           r"_DEFAULT\s+(0x[0-9a-fA-F]+)", registry)[-1]
        defines.append("#define task"+task.title()+"LogSize "+value)
    block = src.split("\n_kgspInitLibosLoggingStructures\n", 1)[1].split("} logInitValues[] =", 1)[1].split("};", 1)[0]
    rows = re.findall(r"{NV_FIRMWARE_TASK_(\w+),\s*(\w+),\s*NV_\w+,\s*NV_(TRUE|FALSE)}", block)
    if [r[0] for r in rows] != ["INIT","INTR","RM","MNOC","DEBUG","ROOT","RM_STATE_MONITOR"]:
        raise ValueError(f"Unexpected task order {rows}")
    names = re.findall(r'\{"(LOG\w+)",\s*"(\w+)"', (root/TAGS).read_text())
    by_prefix = {prefix: tag for tag, prefix in names}
    tags = [by_prefix[t] for t in ("INIT","INTR","RM","MNOC","DBG","ROOT","RMON")]
    tags.append(re.search(r'NV_FIRMWARE_KERNEL_LOG_MEMORY_ID\s+"(\w+)"', (root/TAGS).read_text())[1])
    config = ("const char *tags[]={" + ",".join(map(json.dumps, tags))+"};\n"
              "unsigned sizes[]={"+",".join(r[1] for r in rows)+",0x10000};\n"
              "unsigned radix[]={"+",".join("1" if r[2]=="TRUE" else "0" for r in rows)+",0};\n")
    return (MOCK+"\n".join(defines)+"\n"+config+"static NvU64"+extract("_kgspGenerateInitArgId")
            +"void"+extract("kgspSetupLibosInitArgs_IMPL")+MAIN)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    root = parser.parse_args().open_gpu_root.resolve()
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        (temp/"ref.c").write_text(reference(root))
        subprocess.run(["cc","-std=c11","-I",str((root/HEADER).parent),"ref.c","-o","ref"],cwd=temp,check=True)
        expected = subprocess.check_output([temp/"ref"])
        (temp/"Cargo.toml").write_text('[package]\nname="ada-table"\nversion="0.1.0"\nedition="2021"\n'
            '[dependencies]\nnv-win-core={path='+json.dumps(str(ROOT/"src/nvidia"))+'}\n')
        (temp/"src").mkdir()
        (temp/"src/main.rs").write_text(RUST)
        actual = subprocess.check_output(["cargo","+1.100.1","run","--quiet","--offline"],cwd=temp)
    if len(expected) != 256*4096 or actual != expected:
        offset = next((i for i,(x,y) in enumerate(zip(expected,actual)) if x!=y),min(len(expected),len(actual)))
        raise ValueError(f"Mismatch at case {offset//4096}, byte {offset%4096}")
    print(json.dumps(dict(passed=True, cases=256, bytes_compared=len(actual),
        scope="Compiled public table writer and ID encoder with mocked descriptors. No execution of firmware or verification of DMA visibility.",
        pages_sha256=hashlib.sha256(actual).hexdigest(),
        reference_sha256=hashes(root,[GPU,HEADER,REGISTRY,TAGS,OOM]),
        source_sha256=hashes(ROOT,["src/nvidia/src/gpu/ada_libos.rs","src/nvidia/src/gpu/gsp_boot.rs",
                                  "src/nvidia/tests/ada_libos.rs","tools/check_ada_libos.py"])),indent=2))


if __name__ == "__main__":
    main()
