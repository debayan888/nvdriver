#!/usr/bin/env python3
"""Compare complete public HS staging/start/halt with Rust using host mocks only."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from check_falcon_reset import function
ROOT=Path(__file__).resolve().parents[1]

def declaration(text,kind,name):
    match=re.search(r'typedef '+kind+r' '+name+r'\s*\{',text)
    if not match:raise ValueError('Missing public declaration '+name)
    start=text.index('{',match.start());end=start+1;depth=1
    while depth:depth+=(text[end]=='{')-(text[end]=='}');end+=1
    return text[match.start():text.index(';',end)+1]

def main()->int:
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--open-gpu-root',type=Path,required=True);args=parser.parse_args();ref=args.open_gpu_root.resolve()
    source=ref/'src/nvidia/src/kernel/gpu/gsp/arch/ampere/kernel_gsp_falcon_ga102.c';turing=ref/'src/nvidia/src/kernel/gpu/falcon/arch/turing/kernel_falcon_tu102.c'
    generated=ref/'src/nvidia/generated/g_kernel_gsp_nvoc.h';memdesc=ref/'src/nvidia/generated/g_mem_desc_nvoc.h';common=ref/'src/nvidia/inc/kernel/gpu/falcon/falcon_common.h'
    sdk=ref/'src/common/sdk/nvidia/inc';hw=ref/'src/common/inc/swref/published/ampere/ga102'
    headers=[hw/name for name in ['dev_falcon_v4.h','dev_falcon_second_pri.h','dev_fbif_v4.h','dev_gsp.h','dev_sec_pri.h','dev_gsp_addendum.h','dev_sec_addendum.h']]
    public=source.read_text();tu=turing.read_text();types=generated.read_text()
    c='#include <stdio.h>\n#include <inttypes.h>\n#include "nvstatus.h"\n#include "nvmisc.h"\n'+''.join('#include '+json.dumps(str(p))+'\n' for p in headers)
    for name in ['FLCN_BLK_ALIGNMENT','FLCN_DMEM_VA_INVALID']:c+=re.search(r'^#define '+name+r'[^\n]*',common.read_text(),re.M)[0]+'\n'
    c+=re.search(r'typedef enum\s*\{[^{}]*\}\s*FlcnDmaPollMode;',common.read_text())[0]+'\n'
    c+=re.search(r'^#define ADDR_SYSMEM\s+1[^\n]*',memdesc.read_text(),re.M)[0]+'\n'
    c+='typedef struct{NvU64 address;} MEMORY_DESCRIPTOR;\n'
    for kind,name in [('struct','KernelGspFlcnUcodeBootDirect'),('struct','KernelGspFlcnUcodeBootWithLoader'),('struct','KernelGspFlcnUcodeBootFromHs'),('enum','KernelGspFlcnUcodeBootType'),('struct','KernelGspFlcnUcode')]:c+=declaration(types,kind,name)+'\n'
    c+=re.search(r'typedef struct\s*\{[^{}]*\}\s*DmaPollCondData;',public)[0]+'\n'
    # RM object graph, device registers and time are test boundaries. Native
    # ucode variant declarations and complete algorithm bodies above are actual.
    c=c.replace('typedef struct {\n    KernelFalcon *pKernelFlcn;', 'typedef struct {\n    struct KernelFalcon *pKernelFlcn;')
    c=c.replace('typedef struct{NvU64 address;} MEMORY_DESCRIPTOR;', 'typedef struct{NvU64 address;} MEMORY_DESCRIPTOR;\ntypedef int OBJGPU;typedef int KernelGsp;typedef struct KernelFalcon{NvU32 registerBase,riscvRegisterBase,fbifBase;NvBool bBootFromHs;} KernelFalcon;')
    c+=r'''
typedef NvU64 RmPhysAddr;typedef struct{NvU32 elapsed,timeout;} RMTIMEOUT;
#define GPU_TIMEOUT_DEFAULT 100
#define NV_ASSERT_OR_RETURN(condition,status) do{if(!(condition))return status;}while(0)
#define NV_ASSERT_OK_OR_RETURN(call) do{NV_STATUS s=(call);if(s!=NV_OK)return s;}while(0)
#define NV_CHECK_OK_OR_RETURN(level,call) NV_ASSERT_OK_OR_RETURN(call)
#define NV_PRINTF(...) ((void)0)
#define DBG_BREAKPOINT() ((void)0)
#define memdescGetAddressSpace(desc) ADDR_SYSMEM
#define memdescGetPhysAddr(desc,view,offset) ((desc)->address+(offset))
static NvU32 primary,secondary,q_delay,idle_delay,halt_delay,alias_flag,phase_mask,phase_reads,m0,m1;
static NvBool started;
static NvU32 rd(NvU32 r){NvU32 value;
 if(r==primary+0x624)value=0x100;
 else if(r==primary+0x600)value=0x10003;
 else if(r==primary+NV_PFALCON_FALCON_DMATRFCMD){NvU32 delay=phase_mask==1?q_delay:idle_delay;value=phase_reads++<delay?(phase_mask==1?1:0):(phase_mask==1?0:2);}
 else if(r==primary+NV_PFALCON_FALCON_CPUCTL){value=alias_flag?0x40:0;if(started){if(halt_delay>0)--halt_delay;else value|=0x10;}}
 else if(r==primary+NV_PFALCON_FALCON_MAILBOX0)value=m0^0xa55a0000;
 else if(r==primary+NV_PFALCON_FALCON_MAILBOX1)value=m1^0x5aa50000;
 else{fprintf(stderr,"unexpected register %x\n",r);return 0;}
 printf("R:%08x:%08x;",r,value);return value;
}
static void wr(NvU32 r,NvU32 v){if(r==primary+NV_PFALCON_FALCON_CPUCTL||r==primary+NV_PFALCON_FALCON_CPUCTL_ALIAS)started=NV_TRUE;else if(r==primary+NV_PFALCON_FALCON_MAILBOX0)m0=v;else if(r==primary+NV_PFALCON_FALCON_MAILBOX1)m1=v;printf("W:%08x:%08x;",r,v);}
#define GPU_REG_RD32(g,r) rd(r)
#define GPU_REG_WR32(g,r,v) wr(r,v)
#define kflcnRegRead_HAL(g,f,r) rd((f)->registerBase+(r))
#define kflcnRegWrite_HAL(g,f,r,v) wr((f)->registerBase+(r),v)
#define kflcnRiscvRegWrite_HAL(g,f,r,v) wr((f)->riscvRegisterBase+(r),v)
static void gpuSetTimeout(OBJGPU*g,NvU32 us,RMTIMEOUT*t,NvU32 flags){t->elapsed=0;t->timeout=us;}
static NV_STATUS gpuCheckTimeout(OBJGPU*g,RMTIMEOUT*t){t->elapsed+=50;return t->elapsed>=t->timeout?NV_ERR_TIMEOUT:NV_OK;}
static void osSpinLoop(void){}
static NV_STATUS gpuTimeoutCondWait(OBJGPU*g,NvBool(*cond)(OBJGPU*,void*),void*p,void*unused){RMTIMEOUT t;gpuSetTimeout(g,100,&t,0);phase_reads=0;phase_mask=((DmaPollCondData*)p)->pollMask;for(;;){if(cond(g,p))return NV_OK;NV_STATUS s=gpuCheckTimeout(g,&t);if(s!=NV_OK)return s;}}
'''
    for name in ['s_dmaPollCondFunc','s_dmaPoll_GA102','s_dmaTransfer_GA102','_kgspSetupPkcParams']:c+=function(public,name)+'\n'
    for name in ['kflcnDisableCtxReq_TU102','kflcnStartCpu_TU102','kflcnWaitForHalt_TU102']:c+=function(tu,name)+'\n'
    c+='#define kflcnDisableCtxReq_HAL kflcnDisableCtxReq_TU102\n#define kflcnStartCpu_HAL kflcnStartCpu_TU102\n#define kflcnWaitForHalt_HAL kflcnWaitForHalt_TU102\n'+function(public,'kgspExecuteHsFalcon_GA102')+'\n'
    facts={'FBIF_OFFSET':'NV_PSEC_FBIF_BASE-DRF_BASE(NV_PSEC)','FBIF_CTL':'NV_PFALCON_FBIF_CTL','ALLOW_PHYSICAL_NO_CONTEXT':'DRF_DEF(_PFALCON,_FBIF_CTL,_ALLOW_PHYS_NO_CTX,_ALLOW)','TRANSCFG_MASK':'DRF_SHIFTMASK(NV_PFALCON_FBIF_TRANSCFG_TARGET)|DRF_SHIFTMASK(NV_PFALCON_FBIF_TRANSCFG_MEM_TYPE)','TRANSCFG_COHERENT_PHYSICAL':'DRF_DEF(_PFALCON,_FBIF_TRANSCFG,_TARGET,_COHERENT_SYSMEM)|DRF_DEF(_PFALCON,_FBIF_TRANSCFG,_MEM_TYPE,_PHYSICAL)','DMACTL':'NV_PFALCON_FALCON_DMACTL','BOOTVEC':'NV_PFALCON_FALCON_BOOTVEC','MAILBOX0':'NV_PFALCON_FALCON_MAILBOX0','MAILBOX1':'NV_PFALCON_FALCON_MAILBOX1','CPUCTL':'NV_PFALCON_FALCON_CPUCTL','CPUCTL_ALIAS':'NV_PFALCON_FALCON_CPUCTL_ALIAS','CPU_ALIAS_ENABLED':'DRF_DEF(_PFALCON,_FALCON_CPUCTL,_ALIAS_EN,_TRUE)','CPU_START':'DRF_DEF(_PFALCON,_FALCON_CPUCTL,_STARTCPU,_TRUE)','CPU_HALTED':'DRF_DEF(_PFALCON,_FALCON_CPUCTL,_HALTED,_TRUE)','BROM_SIGNATURE':'NV_PFALCON2_FALCON_BROM_PARAADDR(0)','BROM_ENGINE_MASK':'NV_PFALCON2_FALCON_BROM_ENGIDMASK','BROM_UCODE_ID':'NV_PFALCON2_FALCON_BROM_CURR_UCODE_ID','BROM_UCODE_MASK':'DRF_MASK(NV_PFALCON2_FALCON_BROM_CURR_UCODE_ID_VAL)','BROM_ALGORITHM':'NV_PFALCON2_FALCON_MOD_SEL','BROM_RSA3K':'NV_PFALCON2_FALCON_MOD_SEL_ALGO_RSA3K','NV_TIMEOUT':'NV_ERR_TIMEOUT'}
    c+='int main(int argc,char**argv){if(argc>1){\n'+''.join(f'printf("{name}=%u\\n",(NvU32)({expr}));\n' for name,expr in facts.items())+'return 0;}\n'
    c+=r'''
uint64_t a[17];for(;;){int n=0;for(;n<17;++n){if(scanf("%"SCNu64,&a[n])!=1)break;}if(n!=17)break;
 primary=a[0]==0?DRF_BASE(NV_PGSP):DRF_BASE(NV_PSEC);secondary=a[0]==0?NV_FALCON2_GSP_BASE:NV_FALCON2_SEC_BASE;alias_flag=(NvU32)a[1];q_delay=(NvU32)a[3];idle_delay=(NvU32)a[4];halt_delay=(NvU32)a[5];started=NV_FALSE;m0=m1=0;
 MEMORY_DESCRIPTOR memory={a[6]};KernelGspFlcnUcode image={0};image.bootType=KGSP_FLCN_UCODE_BOOT_FROM_HS;KernelGspFlcnUcodeBootFromHs*u=&image.ucodeBootFromHs;
 u->pUcodeMemDesc=&memory;u->size=(NvU32)a[16];u->codeOffset=(NvU32)a[7];u->imemVa=(NvU32)a[8];u->imemPa=(NvU32)a[9];u->imemSize=(NvU32)a[10];u->dataOffset=(NvU32)a[11];u->dmemPa=(NvU32)a[12];u->dmemSize=(NvU32)a[13];u->dmemVa=FLCN_DMEM_VA_INVALID;u->hsSigDmemAddr=128;u->engineIdMask=a[0]==0?0x400:1;u->ucodeId=(NvU32)a[14];
 KernelFalcon falcon={primary,secondary,a[0]==0?NV_PGSP_FBIF_BASE:NV_PSEC_FBIF_BASE,NV_TRUE};NvU32 first=(NvU32)a[15],second=~(NvU32)a[15];NV_STATUS status=kgspExecuteHsFalcon_GA102(NULL,NULL,&image,&falcon,(a[2]&1)?&first:NULL,(a[2]&2)?&second:NULL);printf("END:%u\n",status);
}return 0;}
'''
    cases=[]
    for engine in range(2):
      for alias in range(2):
       for flags in range(4):
        for q in range(3):
         for idle in range(3):
          for halt in range(3):
           i=len(cases);code=(i%4)*256;va=((i*3)%8)*256;pa=(i%5)*256;cs=(2+i%3)*256;data=4096;dp=(i%4)*256;ds=(2+i%4)*256;image=([0,1,0xff,0x100,0x1ff][i%5]<<40)+0x10000000
           cases.append([engine,alias,flags,q,idle,halt,image,code,va,pa,cs,data,dp,ds,0x100+i%256,0x12340000+i,max(code+cs,data+ds)])
    inputs=''.join(' '.join(map(str,row))+'\n' for row in cases)
    env=os.environ.copy();env.pop('RUSTFLAGS',None);env.pop('CARGO_ENCODED_RUSTFLAGS',None);env['CARGO_TARGET_DIR']=str(ROOT/'target/falcon-hs-reference')
    with tempfile.TemporaryDirectory(prefix='nvwin-hs-reference-') as directory:
      temp=Path(directory);(temp/'src').mkdir();(temp/'reference.c').write_text(c)
      compiled=subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-Wno-unused-parameter','-I',str(sdk),str(temp/'reference.c'),'-o',str(temp/'reference')],capture_output=True,text=True)
      if compiled.returncode:raise ValueError(compiled.stderr)
      expected=subprocess.check_output([str(temp/'reference')],input=inputs,text=True).splitlines()
      manifest='[package]\nname="falcon-hs-reference"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'+f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
      (temp/'Cargo.toml').write_text(manifest);(temp/'src/main.rs').write_text((ROOT/'tools/falcon_hs_reference.rs').read_text())
      command=['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml')]
      actual=subprocess.check_output(command,cwd=ROOT,env=env,input=inputs,text=True).splitlines()
      if len(expected)!=len(cases) or actual!=expected:raise ValueError('HS trace mismatch: '+str([i for i,(x,y)in enumerate(zip(expected,actual)) if x!=y][:12]))
      c_facts=subprocess.check_output([str(temp/'reference'),'--facts'],text=True);r_facts=subprocess.check_output(command+['--','--facts'],cwd=ROOT,env=env,text=True)
      parse=lambda text:dict(line.split('=',1) for line in text.splitlines())
      if parse(c_facts)!=parse(r_facts):raise ValueError('Public/Rust HS constants differ')
      original=(ROOT/'src/nvidia/src/gpu/falcon_hs.rs').read_text()
      changes=[(original.replace('(config & !TRANSCFG_MASK)','(config & !0x10007)'),0),(original.replace('if control & CPU_ALIAS_ENABLED != 0','if false && control & CPU_ALIAS_ENABLED != 0'),next(i for i,row in enumerate(cases)if row[1]==1 and row[3]==0 and row[4]==0))]
      for changed,index in changes:
       if changed==original:raise ValueError('Negative HS site moved')
       (temp/'mutated.rs').write_text(changed)
       candidate='mod candidate {pub mod gpu {pub use nv_win_core::gpu::{falcon_dma,falcon_reset,fwsec};\n'+f'#[path={json.dumps(str(temp/"mutated.rs"))}]pub mod falcon_hs;}}}}\n'
       helper=(ROOT/'tools/falcon_hs_reference.rs').read_text().replace('//! Host-only HS trace producer: generated metadata and scripted I/O, no firmware.','').replace('use nv_win_core::gpu::','use candidate::gpu::')
       (temp/'src/main.rs').write_text(candidate+helper)
       result=subprocess.run(command,cwd=ROOT,env=env,input=inputs,text=True,capture_output=True)
       if result.returncode:raise ValueError('Negative HS code did not execute: '+result.stderr[-2000:])
       lines=result.stdout.splitlines()
       if len(lines)!=len(expected) or lines[index]==expected[index]:raise ValueError('Intended HS trace regression escaped oracle')
    names=['src/nvidia/src/gpu/falcon_hs.rs','src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/fwsec.rs','src/nvidia/tests/falcon_hs.rs','tools/falcon_hs_reference.rs','tools/check_falcon_hs.py','tools/check_falcon_reset.py']
    refs=[source,turing,generated,memdesc,common,*headers,sdk/'nvstatus.h',sdk/'nvstatuscodes.h',sdk/'nvmisc.h',sdk/'nvtypes.h']
    print(json.dumps({'passed':True,'complete_hs_trace_cases':len(cases),'timeout_cases':sum(not line.endswith('END:0')for line in expected),'compiled_constants':len(facts),'negative_trace_checks':2,'scope':'actual complete public HS helper, DMA/PKC/start/halt callees and ucode variants with mocked RM/device/time boundaries; untagged DMEM only; no firmware/Windows/GPU execution','reference_sha256':{str(p.relative_to(ref)):hashlib.sha256(p.read_bytes()).hexdigest()for p in refs},'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest()for name in names}},indent=2));return 0
if __name__=='__main__':raise SystemExit(main())
