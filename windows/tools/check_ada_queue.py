"""Compare initial Ada RMARGS to public NVIDIA queue sizing and argument code."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GPU = "src/nvidia/src/kernel/gpu/gsp/kernel_gsp.c"
QUEUE = "src/nvidia/src/kernel/gpu/gsp/message_queue_cpu.c"
HEADER = "src/nvidia/inc/kernel/gpu/gsp/gsp_init_args.h"
ELEMENT = "src/nvidia/inc/kernel/gpu/gsp/message_queue_priv.h"
TX_HEADER = "src/nvidia/inc/libraries/msgq/msgq_priv.h"
TX_SOURCE = "src/nvidia/src/libraries/msgq/msgq.c"
REGISTRY = "src/nvidia/interface/nvrm_registry.h"

TYPES = r"""
#include <stdint.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>
#include <assert.h>
typedef uint64_t NvU64,NvLength,RmPhysAddr;
typedef uint32_t NvU32;
typedef uint16_t NvU16;
typedef uint8_t NvU8;
#define NV_ABI_STABLE
#define NV_OFFSETOF offsetof
#define NV_ASSERT assert
#define RM_PAGE_SIZE 4096
#define RM_PAGE_SHIFT 12
#define RM_PAGE_MASK 4095
#define NV_FALSE 0
#define NV_OK 0
#define NV_MAX(a,b) ((a)>(b)?(a):(b))
#define NV_DIV_AND_CEIL(a,b) (((a)+(b)-1)/(b))
#define NV_ALIGN_UP(a,b) (NV_DIV_AND_CEIL(a,b)*(b))
#define RM_PAGE_ALIGN_UP(a) NV_ALIGN_UP(a,RM_PAGE_SIZE)
"""
MOCK = r"""
typedef struct {
 NvU32 queueElementHdrSize,queueElementSizeMin,queueElementSizeMax,queueHeaderAlign,
       queueElementAlign,commandQueueSize,statusQueueSize,bEncryptionEnabled,bErrorInjectionEnabled;
} MESSAGE_QUEUE_INFO;
typedef struct {
 MESSAGE_QUEUE_INFO rpcQueues[1];
 NvU64 sharedMemPA,pageTableSize,pageTableEntryCount;
} MESSAGE_QUEUE_COLLECTION;
typedef struct {NvU32 bGpuArchIsZeroFb;} Arch;
typedef struct {Arch *pGpuArch; NvU32 gpuInstance,flags,stack;} OBJGPU;
typedef struct {NvU64 Size;} Desc;
typedef struct {
 GSP_ARGUMENTS_CACHED *pGspArgumentsCached;
 MESSAGE_QUEUE_COLLECTION *pMQCollection;
 NvU32 pagingConfig;
 Desc *pProfilerSamples,*pProfilerSamplesMD,*pCtxswDumpRadix3MD,*pCtxswDumpMemDesc,
      *pSysmemHeapDescriptor,*pRmStateMonitorBuffer,*pRmStateMonitorBufferMD,*pExternalBindata;
 NvU64 externalBindataSize;
} KernelGsp;
#define RPC_TASK_RM_QUEUE_IDX 0
#define gpuIsCCFeatureEnabled(g) ((g)->flags&1)
#define gpuIsBaremetalSecureAiEnabled(g) ((g)->flags&2)
#define IS_SILICON(g) 1
#define NV_REG_STR_RM_GSP_STATUS_QUEUE_SIZE 1
#define NV_REG_STR_RM_GSP_STACK_PLACEMENT 2
#define osReadRegistryDword(g,k,p) ((k)==1?1:(*(p)=(g)->stack,0))
#define FLD_TEST_DRF(a,b,c,d,v) (((v)>>5)&1)
#define portMemSet memset
#define memdescGetPhysAddr(d,a,b) 0
#define memdescGetSize(d) 0
"""
MAIN = r"""
int main(void) {
 Arch arch={0};
 for(unsigned n=0;n<384;n++){
   OBJGPU gpu={&arch,0xffffffffU-n,n,(n/8)%3};
   MESSAGE_QUEUE_COLLECTION mq={0};
   GSP_ARGUMENTS_CACHED args;
   KernelGsp g={&args,&mq,(n&4)?0xffffffffU:0xffffffdfU};
   _getMsgQueueParams(&gpu,&mq);
   mq.sharedMemPA=0x100000000ULL+(NvU64)n*0x200000;
   assert(mq.pageTableSize+mq.rpcQueues[0].commandQueueSize+mq.rpcQueues[0].statusQueueSize==0xc1000);
   kgspPopulateGspRmInitArgs_IMPL(&gpu,&g,NULL);
   if(fwrite(&args,1,sizeof(args),stdout)!=sizeof(args))return 1;
   if(n==0){
       msgqTxHeader tx=tx_header(mq.rpcQueues[0].commandQueueSize,
           mq.rpcQueues[0].queueElementSizeMin,mq.rpcQueues[0].queueElementAlign);
       if(fwrite(&tx,1,sizeof(tx),stdout)!=sizeof(tx))return 1;
   }
 }
}
"""
RUST = """
use nv_win_core::gpu::{ada_libos::*,ada_queue::*,gsp_boot::PageRun};
use std::io::Write;
fn main(){
 let logs=std::array::from_fn(|i|PageRun::new(0x100000*(i as u64+1),LOGS[i].allocation_bytes() as u64));
 let lib=AdaLibos::new(PageRun::new(4096,4096),logs,PageRun::new(8192,4096),None).unwrap();
 let mut shared=vec![0;SHARED_BYTES];
 let mut page=[0xa5;PAGE];
 let mut out=std::io::stdout().lock();
 for n in 0..384u32{
    let runs=[PageRun::new(0x100000000+u64::from(n)*0x200000,SHARED_BYTES as u64)];
    let plan=QueuePlan::new(&lib,&runs).unwrap();
    let args=NormalArgs{
        gpu_instance:u32::MAX-n,paging_config:if n&4!=0{u32::MAX}else{0xffffffdf},
        stack:[StackPlacement::Default,StackPlacement::Libos,StackPlacement::Dmem][((n/8)%3) as usize],
        confidential_compute:n&1!=0,secure_ai:n&2!=0,
    };
    plan.prepare(&mut shared,&mut page,args).unwrap();
    out.write_all(&page[..ARGUMENT_BYTES as usize]).unwrap();
    if n==0 {out.write_all(&shared[COMMAND_OFFSET..COMMAND_OFFSET+32]).unwrap();}
 }
}
"""


def reference(root):
    def section(file, start, end):
        text = (root/file).read_text()
        i = text.index(start)
        return text[i:text.index(end, i)]

    header = section(HEADER, "typedef struct NV_ABI_STABLE MESSAGE_QUEUE_INIT_ARGUMENTS",
                     "ct_assert(sizeof(GSP_ARGUMENTS_CACHED)")
    element = section(ELEMENT, "typedef struct GSP_MSG_QUEUE_ENCRYPTION_TAG",
                      "ct_assert(GSP_MSG_QUEUE_ELEMENT_SIZE_WITH_ENCRYPTION")
    registry = (root/REGISTRY).read_text()
    stack = re.findall(r"^#define NV_REG_STR_RM_GSP_STACK_PLACEMENT_(?:DEFAULT|DMEM|LIBOS)\s+\d+",
                       registry, re.M)
    if not re.search(r"NV_REG_STR_RM_GSP_PAGING_CONFIG_RM_STACK\s+5:5", registry):
        raise ValueError("Unexpected paging bit")
    params = section(QUEUE, "static void\n_getMsgQueueParams\n", "\n}") + "\n}"
    args = section(GPU, "void\nkgspPopulateGspRmInitArgs_IMPL\n", "\n}") + "\n}"
    versions = re.findall(r"^#define MSGQ_VERSION_(?:MAJOR|MINOR) +[0-9]+", (root/TX_HEADER).read_text(), re.M)
    tx = section(TX_HEADER, "typedef struct NV_ABI_STABLE msgqTxHeader", "} msgqTxHeader;")+"} msgqTxHeader;"
    setup = section(TX_SOURCE, "portMemSet(&pQueue->tx,", "// Write our tracking metadata")
    writer = ("msgqTxHeader tx_header(unsigned size,unsigned msgSize,unsigned entryAlign){"
              "struct {msgqTxHeader tx;} q, *pQueue=&q;\n"+setup.replace("return -1;", "abort();")+
              "return q.tx;}")
    return "\n".join([TYPES, "#include <stdlib.h>", header, element, MOCK, *stack, params, args,
                       *versions, tx, writer, MAIN])


def hashes(root, files):
    return {file: hashlib.sha256((root/file).read_bytes()).hexdigest() for file in files}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    root = parser.parse_args().open_gpu_root.resolve()
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        (temp/"ref.c").write_text(reference(root))
        subprocess.run(["cc", "-std=gnu11", "ref.c", "-o", "ref"], cwd=temp, check=True)
        expected = subprocess.check_output([temp/"ref"])
        (temp/"Cargo.toml").write_text('[package]\nname="ada-queue"\nversion="0.1.0"\nedition="2021"\n'
            '[dependencies]\nnv-win-core={path='+json.dumps(str(ROOT/"src/nvidia"))+'}\n')
        (temp/"src").mkdir()
        (temp/"src/main.rs").write_text(RUST)
        actual = subprocess.check_output(["cargo","+1.100.1","run","--offline","--quiet"], cwd=temp)
    if len(expected) != 384*200+32 or actual != expected:
        offset = next((i for i,(x,y) in enumerate(zip(expected,actual)) if x!=y),min(len(expected),len(actual)))
        raise ValueError(f"Mismatch at stream offset {offset}")
    print(json.dumps(dict(passed=True, cases=384, command_headers=1, bytes_compared=len(actual),
        scope="Compiled public queue parameters, msgqTxCreate header block and initial normal-boot RMARGS with mocked platform state. No optional buffers, queue link, encryption or hardware execution.",
        records_sha256=hashlib.sha256(actual).hexdigest(),
        reference_sha256=hashes(root,[GPU,QUEUE,HEADER,ELEMENT,REGISTRY,TX_HEADER,TX_SOURCE]),
        source_sha256=hashes(ROOT,["src/nvidia/src/gpu/ada_queue.rs","src/nvidia/src/gpu/ada_libos.rs",
            "src/nvidia/src/gpu/gsp_boot.rs","src/nvidia/tests/ada_queue.rs","tools/check_ada_queue.py"])),indent=2))


if __name__ == "__main__":
    main()
