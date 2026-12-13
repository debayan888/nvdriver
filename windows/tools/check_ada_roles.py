"""Compare SEC2 policy with pinned public wrappers using host-only boundary mocks."""
import argparse
import hashlib
import itertools
import json
from pathlib import Path
import subprocess
import tempfile

from check_falcon_reset import function

ROOT = Path(__file__).resolve().parents[1]
MOCK = r"""
#include <stdio.h>
#include <inttypes.h>
#include "nvstatus.h"
#include "nvmisc.h"
#include "ada/ad102/dev_gc6_island.h"
#include "ada/ad102/dev_gc6_island_addendum.h"
#include "turing/tu102/dev_fb.h"
#include "turing/tu102/dev_falcon_v4.h"
typedef int OBJGPU, KernelSec2, KernelFalcon, KernelGspFlcnUcode;
typedef struct {int *pScrubberUcode,*pBooterLoadUcode,*pBooterUnloadUcode;} KernelGsp;
static int sec;
static unsigned before,after,gc6,full,fail,result,count;
#define GPU_GET_KERNEL_SEC2(g) (&sec)
#define staticCast(p,t) (p)
#define IS_GPU_GC6_STATE_ENTERING(g) gc6
#define API_GPU_IN_RESET_SANITY_CHECK(g) full
#define NV_PRINTF(...) ((void)0)
#define NV_ASSERT_OR_RETURN(c,s) do{if(!(c))return s;}while(0)
#define NV_ASSERT_OK_OR_RETURN(c) do{NV_STATUS rc=(c);if(rc!=NV_OK)return rc;}while(0)
#define NV_ASSERT_OK(c) ((void)(c))
#define GPU_REG_RD32(g,r) (printf("R%x ",(unsigned)(r)),count++?after:before)
#define kflcnRegRead_HAL(g,f,r) (printf("R%x ",0x840000u+(r)),0u)
#define kflcnReset_HAL(g,f) (printf("Z "),fail==1?NV_ERR_TIMEOUT:NV_OK)
#define kgspIsWpr2Up_HAL kgspIsWpr2Up_TU102
static NV_STATUS kgspExecuteHsFalcon_HAL(OBJGPU*g,KernelGsp*k,int*u,int*f,NvU32*a,NvU32*b){
    if(a&&b){printf("B%x/%x ",*a,*b);*a=result;*b=0x456;}
    else if(!a&&!b)printf("S ");
    else return NV_ERR_INVALID_ARGUMENT;
    return fail==2?NV_ERR_TIMEOUT:NV_OK;
}
"""
MAIN = r"""
int main(void){
    unsigned role,present;
    uint64_t address;
    while(scanf("%u%u%u%u%u%u%" SCNu64 "%u%u",&role,&before,&after,&present,&gc6,&full,&address,&fail,&result)==9){
        int *image=present?&sec:NULL;
        KernelGsp k={image,image,image};
        count=0;
        NV_STATUS rc=role==0?kgspExecuteScrubberIfNeeded_AD102(NULL,&k):
            role==1?kgspExecuteBooterLoad_TU102(NULL,&k,address):
            kgspExecuteBooterUnloadIfNeeded_TU102(NULL,&k,address);
        printf("=%u\n",(unsigned)rc);
    }
}
"""


def cases():
    for a,b,p,f in itertools.product(range(8),range(8),range(2),range(3)):
        yield (0,(a<<29)|15,(b<<29)|7,p,0,0,0,f,0)
    for addr,p,f,m in itertools.product([0,1,1<<32,0x123456789abcdef0,2**64-1],range(2),range(3),[0,1,0xffffffff]):
        yield (1,0,0,p,0,0,addr,f,m)
        for a,b,g,r in itertools.product([15,16,1<<31],[15,16],range(2),range(2)):
            yield (2,a,b,p,g,r,addr,f,m)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--open-gpu-root',required=True,type=Path)
    ref=parser.parse_args().open_gpu_root.resolve()
    arch=ref/'src/nvidia/src/kernel/gpu/gsp/arch'
    sdk=ref/'src/common/sdk/nvidia/inc'
    hw=ref/'src/common/inc/swref/published'
    sources={
        arch/'ada/kernel_gsp_ad102.c':['_kgspIsScrubberCompleted','kgspExecuteScrubberIfNeeded_AD102'],
        arch/'turing/kernel_gsp_tu102.c':['kgspIsWpr2Up_TU102'],
        arch/'turing/kernel_gsp_booter_tu102.c':['s_executeBooterUcode_TU102','kgspExecuteBooterLoad_TU102','kgspExecuteBooterUnloadIfNeeded_TU102']}
    c=MOCK+'\n'.join(function(path.read_text(),name) for path,names in sources.items() for name in names)+MAIN
    facts=[
        'NV_PGC6_BSI_VPR_SECURE_SCRATCH_15',
        'DRF_SHIFT(NV_PGC6_BSI_VPR_SECURE_SCRATCH_15_SCRUBBER_HANDOFF)',
        'DRF_MASK(NV_PGC6_BSI_VPR_SECURE_SCRATCH_15_SCRUBBER_HANDOFF)',
        'NV_PGC6_BSI_VPR_SECURE_SCRATCH_15_SCRUBBER_HANDOFF_DONE',
        'NV_PFB_PRI_MMU_WPR2_ADDR_HI','DRF_SHIFTMASK(NV_PFB_PRI_MMU_WPR2_ADDR_HI_VAL)',
        'NV_ERR_GENERIC','NV_ERR_INVALID_STATE','NV_ERR_GPU_IN_FULLCHIP_RESET','NV_ERR_TIMEOUT']
    emit=''.join('printf("%u ",(unsigned)('+expr+'));' for expr in facts)
    c=c.replace('int main(void){','int main(void){'+emit+'puts("");')
    rows=list(cases())
    inputs=''.join(' '.join(map(str,row))+'\n' for row in rows)
    with tempfile.TemporaryDirectory() as directory:
        tmp=Path(directory)
        (tmp/'src').mkdir()
        def oracle(code):
            (tmp/'ref.c').write_text(code)
            subprocess.run(['cc','-std=c11','-I',sdk,'-I',hw,tmp/'ref.c','-o',tmp/'ref'],check=True)
            return subprocess.check_output([tmp/'ref'],input=inputs,text=True).splitlines()
        expected=oracle(c)
        manifest='[package]\nname="ada-role-reference"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        for name,path in [('core','src/nvidia'),('abi','src/common/abi')]:
            manifest+=f'nv-win-{name}={{path={json.dumps(str(ROOT/path))}}}\n'
        (tmp/'Cargo.toml').write_text(manifest)
        fixture=(ROOT/'src/nvidia/tests/ada_hs_role.rs').read_text()
        (tmp/'src/main.rs').write_text('#![allow(dead_code,unused_imports)]\n'+fixture+'\n'+(ROOT/'tools/ada_role_reference.rs').read_text())
        actual=subprocess.check_output(['cargo','run','--quiet','--offline','--manifest-path',tmp/'Cargo.toml'],input=inputs,text=True).splitlines()
        if actual[0].split()!=expected[0].split() or len(actual[0].split())!=len(facts):
            raise ValueError((expected[0],actual[0]))
        actual=actual[1:]
        expected=expected[1:]
        if len(actual)!=len(rows) or len(expected)!=len(rows):
            raise ValueError('Incomplete role trace')
        strict=0
        for row,x,y in zip(rows,expected,actual):
            role,a,_,present,_,full,_,fail,_=row
            if role==2 and a>=16 and present and not full and fail==1:
                if y!='R1fa828 Z =101' or ' B' not in x:
                    raise ValueError((row,x,y))
                strict+=1
            elif x!=y:
                raise ValueError((row,x,y))
        for site,mutation in [('handoff >=','handoff >'),('mailbox0 != 0','mailbox1 != 0')]:
            changed=oracle(c.replace(site,mutation))[1:]
            if not any(x!=y and x==z for x,y,z in zip(expected,changed,actual)):
                raise ValueError('Undetected role mutation '+site)
    refs=[*sources, sdk/'nvstatuscodes.h',sdk/'nvtypes.h',sdk/'nvmisc.h',
          hw/'ada/ad102/dev_gc6_island.h',hw/'ada/ad102/dev_gc6_island_addendum.h',
          hw/'turing/tu102/dev_fb.h',hw/'turing/tu102/dev_falcon_v4.h']
    paths=['tools/check_ada_roles.py','tools/check_falcon_reset.py','tools/ada_role_reference.rs',
           'src/nvidia/tests/ada_hs_role.rs','src/common/abi/src/lib.rs']
    paths+=['src/nvidia/src/gpu/'+name+'.rs' for name in ('ada_hs_role','falcon_hs','falcon_reset','falcon_dma')]
    print(json.dumps(dict(passed=True,cases=len(rows),exact=len(rows)-strict,strict_unload_reset=strict,
        compiled_facts=len(facts),negative_checks=2,scope='Compiled public wrappers and predicates with mocked reset, HS, register and lifecycle inputs. No hardware execution.',
        source_sha256={p:digest(ROOT/p) for p in paths},
        reference_sha256={str(p.relative_to(ref)):digest(p) for p in refs}),indent=2))


if __name__=='__main__':
    main()
