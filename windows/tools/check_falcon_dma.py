#!/usr/bin/env python3
"""Compile public NVIDIA DMA helpers externally and compare synthetic I/O traces.

No public header/C implementation is copied into the checkout. Host mocks replace
register access and timeout scheduling; no firmware or device is executed.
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
    match=re.search(r'(?:static\s+)?(?:NvBool|NV_STATUS)\s+\n?'+name+r'\s*\(',source)
    if not match:raise ValueError('Missing reference function '+name)
    start=source.index('{',match.start());depth=1;end=start+1
    while depth:
        depth+=(source[end]=='{')-(source[end]=='}');end+=1
    return source[match.start():end]

def main()->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--open-gpu-root',type=Path,required=True)
    args=parser.parse_args();ogkm=args.open_gpu_root.resolve()
    source=ogkm/'src/nvidia/src/kernel/gpu/gsp/arch/ampere/kernel_gsp_falcon_ga102.c'
    header=ogkm/'src/common/inc/swref/published/ampere/ga102/dev_falcon_v4.h'
    sdk=ogkm/'src/common/sdk/nvidia/inc'
    text=source.read_text()
    data=re.search(r'typedef struct\s*\{[^{}]*\}\s*DmaPollCondData;',text)[0]
    c='#include <stdio.h>\n#include <inttypes.h>\n#include "nvmisc.h"\n#include '+json.dumps(str(header))+'\n'
    c+=r'''
typedef int OBJGPU; typedef int KernelFalcon; typedef NvU64 RmPhysAddr; typedef NvU32 NV_STATUS;
typedef enum { FLCN_DMA_POLL_QUEUE_NOT_FULL, FLCN_DMA_POLL_ENGINE_IDLE } FlcnDmaPollMode;
#define FLCN_BLK_ALIGNMENT 256
#define NV_OK 0
#define NV_ERR_TIMEOUT 0x65
#define NV_CHECK_OK_OR_RETURN(level,call) do {NV_STATUS result=(call);if(result!=NV_OK)return result;}while(0)
#define NV_PRINTF(...) ((void)0)
#define DBG_BREAKPOINT() ((void)0)
static NvU32 queue_delay,idle_delay,phase_reads,phase_mask;
static NvU32 kflcnRegRead_HAL(OBJGPU*g,KernelFalcon*f,NvU32 r){
    (void)g;(void)f;NvU32 delay=phase_mask==1?queue_delay:idle_delay;
    NvU32 value=phase_reads++<delay?(phase_mask==1?1:0):(phase_mask==1?0:2);
    printf("R:%08x:%08x;",r,value);return value;
}
static void kflcnRegWrite_HAL(OBJGPU*g,KernelFalcon*f,NvU32 r,NvU32 v){(void)g;(void)f;printf("W:%08x:%08x;",r,v);}
'''
    c+=data+'\n'+function(text,'s_dmaPollCondFunc')+'\n'
    c+=r'''
static NV_STATUS gpuTimeoutCondWait(OBJGPU*g,NvBool (*cond)(OBJGPU*,void*),void*p,void*unused){
    (void)unused;phase_reads=0;phase_mask=((DmaPollCondData*)p)->pollMask;
    for(int i=0;i<4;++i){if(cond(g,p))return NV_OK;}return NV_ERR_TIMEOUT;
}
'''
    c+=function(text,'s_dmaPoll_GA102')+'\n'+function(text,'s_dmaTransfer_GA102')+'\n'
    c+=r'''
int main(void){uint64_t src;unsigned dest,off,size,cmd,q,idle;
    while(scanf("%"SCNu64" %u %u %u %u %u %u",&src,&dest,&off,&size,&cmd,&q,&idle)==7){
        queue_delay=q;idle_delay=idle;unsigned status=s_dmaTransfer_GA102(NULL,NULL,dest,off,src,size,cmd);
        printf("END:%u\n",status);
    }return 0;
}
'''
    cases=[];reference=[]
    for i in range(768):
        high=[0,1,0xff,0x100,0x1fe,0x1ff][(i//2)%6]
        image=(high<<40)+0x1000_0000+(i<<16);code=(i%8)*256;va=((i*3)%16)*256
        if i%64==0: image=(1<<40)+0x100;va=0x800
        pa=(i%7)*256;data=0x4000;dp=(i%11)*256;cs=(1+i%9)*256;ds=(1+i%13)*256
        which=i%2;q=(i//2)%5;idle=(i//10)%5
        cases.append([image,code,va,pa,data,dp,cs,ds,which,q,idle])
        reference.append([image+code-va if which==0 else image+data,pa if which==0 else dp,va if which==0 else 0,cs if which==0 else ds,0x614 if which==0 else 0x600,q,idle])
    settings=os.environ.copy();settings.pop('RUSTFLAGS',None);settings.pop('CARGO_ENCODED_RUSTFLAGS',None)
    settings['CARGO_TARGET_DIR']=str(ROOT/'target/falcon-dma-reference')
    inputs=lambda rows:''.join(' '.join(map(str,row))+'\n' for row in rows)
    with tempfile.TemporaryDirectory(prefix='nvwin-falcon-dma-') as directory:
        temp=Path(directory);(temp/'src').mkdir();(temp/'reference.c').write_text(c)
        subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-I',str(sdk),str(temp/'reference.c'),'-o',str(temp/'reference')],check=True)
        c_trace=subprocess.check_output([str(temp/'reference')],input=inputs(reference),text=True).splitlines()
        manifest='[package]\nname="falcon-dma-reference"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
        (temp/'Cargo.toml').write_text(manifest);(temp/'src/main.rs').write_text((ROOT/'tools/falcon_dma_reference.rs').read_text())
        rust_trace=subprocess.check_output(['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml')],cwd=ROOT,env=settings,input=inputs(cases),text=True).splitlines()
        if len(c_trace)!=len(cases) or len(rust_trace)!=len(cases):raise ValueError('Trace count mismatch')
        differences=[i for i,(a,b) in enumerate(zip(c_trace,rust_trace)) if a!=b]
        if differences:raise ValueError('Public DMA trace mismatch at '+str(differences[:8]))
        original=(ROOT/'src/nvidia/src/gpu/falcon_dma.rs').read_text()
        queue_guard='poll(io, falcon_base + DMA_COMMAND, DMA_FULL, 0, max_reads)?;'
        virtual_sub='address.checked_sub(u64::from(ucode.boot_addr))'
        if original.count(queue_guard)!=2 or original.count(virtual_sub)!=1:
            raise ValueError('Negative change site moved; review the intended regression')
        for changed,case in [(original.replace(queue_guard,'/* negative: skipped initial queue guard */',1),0),
                             (original.replace(virtual_sub,'address.checked_sub(0)'),2)]:
            (temp/'mutated.rs').write_text(changed)
            candidate='mod candidate { pub mod gpu { pub use nv_win_core::gpu::ga10x_gsp;\n'
            candidate+=f'#[path={json.dumps(str(ROOT/"src/nvidia/src/gpu/fwsec.rs"))}] pub mod fwsec;\n'
            candidate+=f'#[path={json.dumps(str(temp/"mutated.rs"))}] pub mod falcon_dma; }} }}\n'
            helper=(ROOT/'tools/falcon_dma_reference.rs').read_text()
            # The helper has a module-level inner doc; keep it before declarations.
            helper=helper.replace('//! Host-only trace producer for check_falcon_dma.py; generated records, no GPU.','')
            helper=helper.replace('use nv_win_core::gpu::','use candidate::gpu::')
            (temp/'src/main.rs').write_text(candidate+helper)
            mutation=subprocess.run(['cargo','+1.100.1','run','--offline','--quiet','--manifest-path',str(temp/'Cargo.toml')],cwd=ROOT,env=settings,input=inputs(cases),text=True,capture_output=True)
            if mutation.returncode: raise ValueError('Negative probe did not execute successfully: '+mutation.stderr[-2000:])
            lines=mutation.stdout.splitlines()
            if len(lines)!=len(c_trace) or lines[case]==c_trace[case]:
                raise ValueError('Intended queue/virtual-base regression escaped the public trace oracle')
    names=['src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/fwsec.rs','src/nvidia/tests/falcon_dma.rs','tools/falcon_dma_reference.rs','tools/check_falcon_dma.py']
    report={'passed':True,'trace_cases':len(cases),'negative_trace_checks':2,'timed_out_cases':sum(not row.endswith('END:0') for row in c_trace),
        'scope':'actual public s_dmaPollCondFunc/s_dmaPoll_GA102/s_dmaTransfer_GA102 with mocked register/time boundary; geometry mapped explicitly by host harness; no reset/CPU launch/Windows/GPU execution',
        'reference_sha256':{str(p.relative_to(ogkm)):hashlib.sha256(p.read_bytes()).hexdigest() for p in [source,header,sdk/'nvmisc.h',sdk/'nvtypes.h']},
        'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    print(json.dumps(report,indent=2));return 0

if __name__=='__main__':raise SystemExit(main())
