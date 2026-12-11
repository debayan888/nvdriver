#!/usr/bin/env python3
"""Compile selected actual public reset HALs and compare mocked register traces.

Reference C/headers stay outside the repo. This executes host mocks, never GPU
firmware or a Windows driver. Strict core-switch failure propagation is reported
as a deliberate difference from the public void HAL's log-and-continue behavior.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]

def function(source,name):
    m=re.search(r'(?:static\s+)?(?:void|NvBool|NV_STATUS)\s+'+name+r'\s*\(',source)
    if not m:raise ValueError('Missing public function '+name)
    start=source.index('{',m.start());depth=1;end=start+1
    while depth:
        depth+=(source[end]=='{')-(source[end]=='}');end+=1
    return source[m.start():end]

def main()->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--open-gpu-root',type=Path,required=True)
    args=parser.parse_args();ref=args.open_gpu_root.resolve();base=ref/'src/nvidia/src/kernel/gpu'
    amp=base/'falcon/arch/ampere/kernel_falcon_ga102.c';turing=base/'falcon/arch/turing/kernel_falcon_tu102.c'
    sec2=base/'sec2/arch/turing/kernel_sec2_tu102.c';gsp=base/'gsp/arch/turing/kernel_gsp_tu102.c'
    hardware=ref/'src/common/inc/swref/published/ampere/ga102';sdk=ref/'src/common/sdk/nvidia/inc'
    common=ref/'src/nvidia/inc/kernel/gpu/falcon/falcon_common.h'
    headers=[hardware/name for name in ['dev_falcon_v4.h','dev_falcon_v4_addendum.h','dev_riscv_pri.h','dev_sec_pri.h','dev_gsp.h','dev_falcon_second_pri.h']]
    public={p:p.read_text() for p in [amp,turing,sec2,gsp]}
    c='#include <stdio.h>\n#include "nvmisc.h"\n'
    c+=''.join('#include '+json.dumps(str(p))+'\n' for p in headers)
    count=re.search(r'^#define FLCN_RESET_PROPAGATION_DELAY_COUNT\s+\d+',common.read_text(),re.M)[0]
    c+=count+'\n'
    for name in ['PRE_RESET_TIMEOUT_US','PRE_RESET_PRE_SILICON_TIMEOUT_US']:
        c+=re.search(r'^#define '+name+r'\s+\d+',public[amp],re.M)[0]+'\n'
    for name in ['privErrVal','privErrMask']:
        c+=re.search(r'const NvU32 '+name+r'\s*=\s*0x[0-9a-fA-F]+;',public[amp])[0]+'\n'
    c+=r'''
typedef NvU32 NV_STATUS;typedef struct {NvU32 chipId0;} OBJGPU;
typedef struct {NvU32 registerBase,riscvRegisterBase;} KernelFalcon;
typedef KernelFalcon KernelSec2;typedef KernelFalcon KernelGsp;
typedef struct {NvU32 elapsed,deadline;} RMTIMEOUT;
#define NV_OK 0
#define NV_ERR_TIMEOUT 0x65
#define NV_ERR_GPU_IN_FULLCHIP_RESET 0xaa
#define NV_ERR_GPU_IS_LOST 0xbb
#define GPU_TIMEOUT_DEFAULT 100
#define GPU_TIMEOUT_FLAGS_TMR 0
#define GPU_TIMEOUT_FLAGS_BYPASS_THREAD_STATE 0
#define GPU_TIMEOUT_FLAGS_BYPASS_JOURNAL_LOG 0
#define IS_SILICON(g) 1
#define IS_EMULATION(g) 0
#define API_GPU_IN_RESET_SANITY_CHECK(g) 0
#define API_GPU_ATTACHED_SANITY_CHECK(g) 1
#define NV_ASSERT_OK_OR_RETURN(expr) do{NV_STATUS st=(expr);if(st!=NV_OK)return st;}while(0)
#define NV_ASSERT_OK(expr) ((void)(expr))
#define NV_ASSERT_OR_RETURN(cond,status) do{if(!(cond))return(status);}while(0)
#define NV_ASSERT_OK_FAILED(...) ((void)0)
#define NV_PRINTF(...) ((void)0)
#define reinterpretCast(p,type) ((type)(p))
static NvU32 primary,secondary,pre,scrub,mode,core_delay,word;
static int started,scrubbed,switched;
static NvU32 rd(OBJGPU*g,NvU32 r){(void)g;NvU32 v;
    if((r==NV_PSEC_FALCON_ENGINE || r==NV_PGSP_FALCON_ENGINE)){v=word;started=1;}
    else if(r==primary+NV_PFALCON_FALCON_HWCFG2){
        if(!started){if(pre>0){--pre;v=0;}else v=0x80000000;}
        else if(!scrubbed){if(scrub>0){--scrub;v=0x1000;}else{scrubbed=1;v=0;}}
        else v=mode==0?0:0x400;
    }else if(r==secondary+NV_PRISCV_RISCV_BCR_CTRL){
        if(!switched)v=mode==2?0x10:0;
        else if(core_delay>0){--core_delay;v=0;}else v=1;
    }else{fprintf(stderr,"unexpected register %x\n",r);return 0;}
    printf("R:%08x:%08x;",r,v);return v;
}
static void wr(OBJGPU*g,NvU32 r,NvU32 v){(void)g;
    if((r==NV_PSEC_FALCON_ENGINE || r==NV_PGSP_FALCON_ENGINE))word=v;
    else if(r==secondary+NV_PRISCV_RISCV_BCR_CTRL)switched=1;
    printf("W:%08x:%08x;",r,v);
}
#define GPU_REG_RD32(g,r) rd(g,r)
#define GPU_FLD_WR_DRF_DEF(g,d,r,f,c) wr(g,NV##d##r,FLD_SET_DRF(d,r,f,c,rd(g,NV##d##r)))
#define kflcnRegRead_HAL(g,f,r) rd(g,(f)->registerBase+(r))
#define kflcnRegWrite_HAL(g,f,r,v) wr(g,(f)->registerBase+(r),v)
#define kflcnRiscvRegRead_HAL(g,f,r) rd(g,(f)->riscvRegisterBase+(r))
#define kflcnRiscvRegWrite_HAL(g,f,r,v) wr(g,(f)->riscvRegisterBase+(r),v)
static void gpuSetTimeout(OBJGPU*g,NvU32 us,RMTIMEOUT*t,NvU32 flags){(void)g;(void)flags;t->elapsed=0;t->deadline=us;}
static NV_STATUS gpuCheckTimeout(OBJGPU*g,RMTIMEOUT*t){(void)g;t->elapsed+=50;return t->elapsed>=t->deadline?NV_ERR_TIMEOUT:NV_OK;}
static void osSpinLoop(void){}
static void kflcnSetRiscvMode(KernelFalcon*f,NvBool value){(void)f;(void)value;}
static NV_STATUS gpuTimeoutCondWait(OBJGPU*g,NvBool(*cond)(OBJGPU*,void*),void*p,void*unused){
    (void)unused;RMTIMEOUT t;gpuSetTimeout(g,100,&t,0);
    for(;;){if(cond(g,p))return NV_OK;NV_STATUS st=gpuCheckTimeout(g,&t);if(st!=NV_OK)return st;osSpinLoop();}
}
'''
    # Public per-engine reset routines use absolute ENGINE registers.
    c+=function(public[turing],'kflcnIsRiscvCpuEnabled_TU102')+'\n'
    c+='#define kflcnIsRiscvCpuEnabled_HAL kflcnIsRiscvCpuEnabled_TU102\n'
    c+=function(public[amp],'kflcnPreResetWait_GA102')+'\n'
    c+=function(public[amp],'_kflcnWaitForScrubbingToFinish')+'\n'
    c+=function(public[amp],'kflcnWaitForResetToFinish_GA102')+'\n'
    c+=function(public[amp],'kflcnSwitchToFalcon_GA102')+'\n'
    c+=function(public[sec2],'ksec2ResetHw_TU102')+'\n'
    c+=function(public[gsp],'kgspResetHw_TU102')+'\n'
    c+=r'''
static NV_STATUS kflcnResetHw(OBJGPU*g,KernelFalcon*f){return f->registerBase==DRF_BASE(NV_PSEC)?ksec2ResetHw_TU102(g,f):kgspResetHw_TU102(g,f);}
#define kflcnPreResetWait_HAL kflcnPreResetWait_GA102
#define kflcnWaitForResetToFinish_HAL kflcnWaitForResetToFinish_GA102
#define kflcnSwitchToFalcon_HAL kflcnSwitchToFalcon_GA102
'''
    c+=function(public[turing],'kflcnReset_TU102')+'\n'
    c+=r'''
int main(int argc,char**argv){unsigned engine,chip;
    if(argc>1){
        printf("GSP_BASE=%llu\n",(unsigned long long)(NvU32)(DRF_BASE(NV_PGSP)));
        printf("SEC2_BASE=%llu\n",(unsigned long long)(NvU32)(DRF_BASE(NV_PSEC)));
        printf("SECONDARY_OFFSET=%llu\n",(unsigned long long)(NvU32)(NV_FALCON2_SEC_BASE-DRF_BASE(NV_PSEC)));
        printf("GSP_SECONDARY=%llu\n",(unsigned long long)(NvU32)(NV_FALCON2_GSP_BASE));
        printf("SEC2_SECONDARY=%llu\n",(unsigned long long)(NvU32)(NV_FALCON2_SEC_BASE));
        printf("HWCFG2=%llu\n",(unsigned long long)(NvU32)(NV_PFALCON_FALCON_HWCFG2));
        printf("ENGINE=%llu\n",(unsigned long long)(NvU32)(NV_PSEC_FALCON_ENGINE-DRF_BASE(NV_PSEC)));
        printf("RM=%llu\n",(unsigned long long)(NvU32)(NV_PFALCON_FALCON_RM));
        printf("BCR_CTRL=%llu\n",(unsigned long long)(NvU32)(NV_PRISCV_RISCV_BCR_CTRL));
        printf("RESET_READY=%llu\n",(unsigned long long)(NvU32)(DRF_DEF(_PFALCON,_FALCON_HWCFG2,_RESET_READY,_TRUE)));
        printf("MEM_SCRUBBING=%llu\n",(unsigned long long)(NvU32)(DRF_SHIFTMASK(NV_PFALCON_FALCON_HWCFG2_MEM_SCRUBBING)));
        printf("RISCV_ENABLED=%llu\n",(unsigned long long)(NvU32)(DRF_DEF(_PFALCON,_FALCON_HWCFG2,_RISCV,_ENABLE)));
        printf("CORE_RISCV=%llu\n",(unsigned long long)(NvU32)(DRF_DEF(_PRISCV_RISCV,_BCR_CTRL,_CORE_SELECT,_RISCV)));
        printf("CORE_VALID=%llu\n",(unsigned long long)(NvU32)(DRF_DEF(_PRISCV_RISCV,_BCR_CTRL,_VALID,_TRUE)));
        printf("RESET_PROPAGATION_READS=%llu\n",(unsigned long long)(NvU32)(FLCN_RESET_PROPAGATION_DELAY_COUNT));
        printf("PRE_RESET_TIMEOUT_US=%llu\n",(unsigned long long)(NvU32)(PRE_RESET_TIMEOUT_US));
        printf("PRIV_ERROR_MASK=%llu\n",(unsigned long long)(NvU32)(privErrMask));
        printf("PRIV_ERROR_VALUE=%llu\n",(unsigned long long)(NvU32)(privErrVal));
        return 0;
    }

    while(scanf("%u %u %u %u %u %u %u",&engine,&pre,&scrub,&mode,&core_delay,&word,&chip)==7){
        primary=engine==0?DRF_BASE(NV_PGSP):DRF_BASE(NV_PSEC);secondary=engine==0?NV_FALCON2_GSP_BASE:NV_FALCON2_SEC_BASE;
        started=scrubbed=switched=0;OBJGPU gpu={chip};KernelFalcon falcon={primary,secondary};
        NV_STATUS status=kflcnReset_TU102(&gpu,&falcon);printf("END:%u\n",status);
    }return 0;
}
'''
    cases=[]
    for engine in range(2):
        for pre in range(5):
            for scrub in range(4):
                for mode in range(3):
                    for switch in range(4):
                        cases.append([engine,pre,scrub,mode,switch,0xa5a50000|(pre<<8),0x197000a1+scrub])
    inputs=''.join(' '.join(map(str,row))+'\n' for row in cases)
    settings=os.environ.copy();settings.pop('RUSTFLAGS',None);settings.pop('CARGO_ENCODED_RUSTFLAGS',None)
    settings['CARGO_TARGET_DIR']=str(ROOT/'target/falcon-reset-reference')
    with tempfile.TemporaryDirectory(prefix='nvwin-falcon-reset-') as directory:
        temp=Path(directory);(temp/'src').mkdir();(temp/'reference.c').write_text(c)
        compiled=subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-Wno-unused-parameter','-I',str(sdk),str(temp/'reference.c'),'-o',str(temp/'reference')],capture_output=True,text=True)
        if compiled.returncode:raise SystemExit(compiled.stderr)
        reference=subprocess.check_output([str(temp/'reference')],input=inputs,text=True).splitlines()
        manifest='[package]\nname="falcon-reset-reference"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
        (temp/'Cargo.toml').write_text(manifest);(temp/'src/main.rs').write_text((ROOT/'tools/falcon_reset_reference.rs').read_text())
        actual=subprocess.check_output(['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml')],cwd=ROOT,env=settings,input=inputs,text=True).splitlines()
        if len(reference)!=len(cases) or len(actual)!=len(cases):raise ValueError('Trace count differs')
        c_facts=subprocess.check_output([str(temp/'reference'),'--facts'],text=True)
        rust_facts=subprocess.check_output(['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml'),'--','--facts'],cwd=ROOT,env=settings,text=True)
        parse=lambda text:dict(line.split('=',1) for line in text.splitlines())
        if parse(c_facts)!=parse(rust_facts):raise ValueError('Compiled public/Rust reset facts differ: '+repr((parse(c_facts),parse(rust_facts))))
        strict=[];differences=[];normalized=[]
        for index,(row,wanted,got) in enumerate(zip(cases,reference,actual)):
            engine,pre,scrub,mode,switch,word,chip=row
            if scrub<2 and mode==2 and switch>=2:
                # Public core-switch HAL logs its timeout and returns void; our
                # checked API stops before RM. Verify exactly this difference.
                rm=(0x110000 if engine==0 else 0x840000)+0x84
                suffix=f'W:{rm:08x}:{chip:08x};END:0'
                if not wanted.endswith(suffix):raise ValueError('Public failure policy changed')
                wanted=wanted[:-len(suffix)]+'END:101';strict.append(index)
            normalized.append(wanted)
            if got!=wanted:differences.append(index)
        if differences:raise ValueError('Reset trace mismatch: '+str(differences[:12]))
        original=(ROOT/'src/nvidia/src/gpu/falcon_reset.rs').read_text()
        reads='0..RESET_PROPAGATION_READS'
        failure='return Err(NvStatus::TIMEOUT);'
        if original.count(reads)!=1 or original.count(failure)!=1:raise ValueError('Negative sites moved')
        for changed,index in [(original.replace(reads,'0..0'),0),(original.replace(failure,'return Ok(CoreSelection::Switched);'),strict[0])]:
            (temp/'mutated.rs').write_text(changed)
            candidate='mod candidate { pub mod gpu { pub use nv_win_core::gpu::falcon_dma;\n'
            candidate+=f'#[path={json.dumps(str(temp/"mutated.rs"))}] pub mod falcon_reset; }} }}\n'
            helper=(ROOT/'tools/falcon_reset_reference.rs').read_text()
            helper=helper.replace('//! Host-only model for public reset trace comparison. No device is opened.','')
            helper=helper.replace('use nv_win_core::gpu::','use candidate::gpu::')
            (temp/'src/main.rs').write_text(candidate+helper)
            mutation=subprocess.run(['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml')],cwd=ROOT,env=settings,input=inputs,text=True,capture_output=True)
            if mutation.returncode:raise ValueError('Negative probe did not execute: '+mutation.stderr[-2000:])
            lines=mutation.stdout.splitlines()
            if len(lines)!=len(normalized) or lines[index]==normalized[index]:raise ValueError('Intended propagation/failure regression escaped oracle')
    names=['src/nvidia/src/gpu/falcon_reset.rs','src/nvidia/tests/falcon_reset.rs','tools/check_falcon_reset.py','tools/falcon_reset_reference.rs']
    paths=[amp,turing,sec2,gsp,common,*headers,sdk/'nvmisc.h',sdk/'nvtypes.h']
    report={'passed':True,'trace_cases':len(cases),'compiled_register_facts':18,'negative_trace_checks':2,'exact_public_trace_cases':len(cases)-len(strict),'strict_core_timeout_cases':len(strict),
        'scope':'actual public reset/selector HALs with synthetic register and timeout boundaries; physical-silicon HAL selection supplied by harness; strict core-switch failure is an explicit difference; no Windows/GPU execution',
        'reference_sha256':{str(p.relative_to(ref)):hashlib.sha256(p.read_bytes()).hexdigest() for p in paths},
        'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    print(json.dumps(report,indent=2));return 0

if __name__=='__main__':raise SystemExit(main())
