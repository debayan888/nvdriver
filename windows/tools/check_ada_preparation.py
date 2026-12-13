#!/usr/bin/env python3
"""Test the actual native 21-buffer preparation owner with bounded OS mocks."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]


def main()->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--report',type=Path,default=ROOT/'target/ada-preparation/result.json')
    args=parser.parse_args();nt=(ROOT/'kernel-wddm/src/nt.rs').read_text()
    aliases='use core::ffi::c_void;\n'+'\n'.join(re.search(r'pub type '+name+r'\b.*?;',nt)[0] for name in ('Handle','Pvoid','NtStatusRaw'))
    aliases+='\n'+'\n'.join(re.search(r'pub const '+name+r'\b.*?;',nt)[0] for name in ('POOL_FLAG_NON_PAGED','NVWIN_POOL_TAG'))
    with tempfile.TemporaryDirectory(prefix='nvwin-ada-preparation-') as directory:
        temp=Path(directory);(temp/'src/support').mkdir(parents=True)
        manifest='[package]\nname="ada-preparation-boundary"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
        (temp/'Cargo.toml').write_text(manifest);(temp/'src/nt_aliases.rs').write_text(aliases)
        for name in ('ada_artifacts.rs','boot_artifacts.rs','gsp_elf.rs'):
            shutil.copyfile(ROOT/'src/nvidia/tests/support'/name,temp/'src/support'/name)
        fixture=(ROOT/'src/nvidia/tests/fwsec_preparation.rs').read_text()
        (temp/'src/rom_fixture.rs').write_text('\n'.join(re.search(r'^fn '+name+r'\(.*?^\}',fixture,re.M|re.S)[0] for name in ('w16','w32','rom','executable_fixture')))
        ddi=(ROOT/'kernel-wddm/src/dxgk.rs').read_text()
        definitions=''.join('#[repr(C)]\n'+re.search(r'^(?:pub )?struct '+name+r' \{.*?^\}',ddi,re.M|re.S)[0]+'\n'
                            for name in ('WddmDeviceWrapper','DxgkArgCreateDevice'))
        callbacks=ddi[ddi.index('unsafe extern "system" fn dxgk_ddi_create_device('):ddi.index('unsafe extern "system" fn dxgk_ddi_create_allocation(')]
        (temp/'src/device_callbacks.rs').write_text(definitions+callbacks)
        module=''
        for file,name in [('laptop_boot.rs','laptop_boot'),('wddm_memory.rs','wddm_memory'),('wddm_interface.rs','wddm_interface'),('ada_preparation.rs','preparation')]:
            module+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src"/file))}] mod {name};\n'
        harness=(ROOT/'tools/ada_preparation_boundary_tests.rs').read_text();(temp/'src/lib.rs').write_text(module+harness)
        subprocess.run(['cargo','+1.100.1','test','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib','--','--test-threads=1','--show-output'],cwd=ROOT,check=True)
        # Type-check the actual APIs: lifetimes must prohibit premature release,
        # duplicate CPU start and competing mutable I/O while a token is live.
        snippets = [
            ('frts_close','E0502',
             'fn lifetime_probe(owner:&mut AdaPreparedMemory,rom:&[u8]){let command=owner.frts_region().unwrap().plan(rom,0).unwrap();unsafe{owner.close()};std::hint::black_box(command.required_image_bytes());}',
             'fn lifetime_probe(owner:&mut AdaPreparedMemory,rom:&[u8]){let command=owner.frts_region().unwrap().plan(rom,0).unwrap();std::hint::black_box(command.required_image_bytes());unsafe{owner.close()};}'),
            ('active_dma_lease','E0505',
             'fn lifetime_probe(mut b:preparation::AdaDmaBacking){let l=b.lease(PreparedHs::Scrubber).unwrap();let _o=unsafe{b.into_quiescent()};std::hint::black_box(l.plan());}',
             'fn lifetime_probe(mut b:preparation::AdaDmaBacking){let l=b.lease(PreparedHs::Scrubber).unwrap();std::hint::black_box(l.plan());let _o=unsafe{b.into_quiescent()};}'),
            ('unsafe_reclaim','E0133',
             'fn lifetime_probe(b:preparation::AdaDmaBacking){drop(b.into_quiescent());}',
             'fn lifetime_probe(b:preparation::AdaDmaBacking){drop(unsafe{b.into_quiescent()});}'),
            ('owner_close', 'E0502',
             'fn lifetime_probe(owner:&mut AdaPreparedMemory){let lease=owner.hs_launch_lease(PreparedHs::BooterLoad).unwrap();unsafe{owner.close()};std::hint::black_box(lease.plan());}',
             'fn lifetime_probe(owner:&mut AdaPreparedMemory){let lease=owner.hs_launch_lease(PreparedHs::BooterLoad).unwrap();std::hint::black_box(lease.plan());unsafe{owner.close()};}'),
            ('owner_drop', 'E0505',
             'fn lifetime_probe(owner:AdaPreparedMemory){let lease=owner.hs_launch_lease(PreparedHs::BooterLoad).unwrap();drop(owner);std::hint::black_box(lease.plan());}',
             'fn lifetime_probe(owner:AdaPreparedMemory){let lease=owner.hs_launch_lease(PreparedHs::BooterLoad).unwrap();std::hint::black_box(lease.plan());drop(owner);}'),
            ('single_start', 'E0382',
             "fn lifetime_probe<H:nv_win_core::gpu::falcon_reset::FalconResetIo>(token:nv_win_core::gpu::falcon_hs::StagedHs<'_ ,H>){let _=token.start_and_wait();let _=token.start_and_wait();}",
             "fn lifetime_probe<H:nv_win_core::gpu::falcon_reset::FalconResetIo>(token:nv_win_core::gpu::falcon_hs::StagedHs<'_ ,H>){let _=token.start_and_wait();}"),
            ('exclusive_io', 'E0499',
             'fn lifetime_probe<H:nv_win_core::gpu::falcon_reset::FalconResetIo>(plan:&nv_win_core::gpu::falcon_hs::HsLaunchPlan,io:&mut H,limits:nv_win_core::gpu::falcon_hs::HsLimits){let token=plan.stage(io,Default::default(),limits).unwrap();let _=io.now_us();let _=token.start_and_wait();}',
             'fn lifetime_probe<H:nv_win_core::gpu::falcon_reset::FalconResetIo>(plan:&nv_win_core::gpu::falcon_hs::HsLaunchPlan,io:&mut H,limits:nv_win_core::gpu::falcon_hs::HsLimits){let token=plan.stage(io,Default::default(),limits).unwrap();let _=token.start_and_wait();let _=io.now_us();}'),
        ]
        for name, expected, rejected, accepted in snippets:
            for bad, snippet in ((False, accepted), (True, rejected)):
                (temp/'src/lib.rs').write_text(module+harness+'\n'+snippet)
                result=subprocess.run(['cargo','+1.100.1','check','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib','--message-format=json'],cwd=ROOT,capture_output=True,text=True)
                errors=[]
                for line in result.stdout.splitlines():
                    message=json.loads(line)
                    if message.get('reason')=='compiler-message' and message['message']['level']=='error':
                        errors.append((message['message'].get('code') or {}).get('code'))
                if (not bad and result.returncode) or (bad and (result.returncode==0 or errors!=[expected])):
                    raise RuntimeError(f'{name} lifetime check failed: expected {expected if bad else "success"}, got {errors}\n{result.stderr}')

    names=['kernel-wddm/src/dxgk.rs','src/nvidia/src/wddm_state.rs','kernel-wddm/src/laptop_boot.rs','kernel-wddm/src/ada_preparation.rs','kernel-wddm/src/wddm_memory.rs','kernel-wddm/src/wddm_interface.rs','kernel-wddm/src/lib.rs','kernel-wddm/src/nt.rs',
        'src/nvidia/src/gpu/ada_queue.rs','src/nvidia/src/gpu/ada_libos.rs','src/nvidia/src/gpu/ada_hs_role.rs','src/nvidia/src/gpu/falcon_reset.rs','src/nvidia/src/gpu/falcon_hs.rs','src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/ada_artifacts.rs','src/nvidia/src/gpu/ada_wpr.rs','src/nvidia/src/gpu/boot_artifacts.rs','src/nvidia/src/gpu/fwsec.rs',
        'src/nvidia/src/gpu/gsp_boot.rs','src/nvidia/src/gpu/gsp_payload.rs','src/nvidia/src/gpu/gsp_image.rs',
        'src/nvidia/tests/support/ada_artifacts.rs','src/nvidia/tests/support/boot_artifacts.rs','src/nvidia/tests/support/gsp_elf.rs',
        'src/nvidia/tests/fwsec_preparation.rs','tools/ada_preparation_boundary_tests.rs','tools/check_ada_preparation.py']
    report={'passed':True,'host_preparation_tests':14,'device_lifetime_tests':1,'object_acquisition_failure_paths':63,'private_allocation_failure_paths':2,'compile_fail_lifetime_checks':len(snippets),
        'scope':'actual native preparation, binding and WDDM allocation modules; simulated normal boot through FRTS, mocked NT pool/Dxgkrnl and generated records only; no Windows/GPU execution',
        'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    args.report.parent.mkdir(parents=True,exist_ok=True);args.report.write_text(json.dumps(report,indent=2)+'\n')
    print('PASS: exact 21-buffer bytes/addresses; 63 object and 2 private-allocation failures; budget, aliases, engine/signature preflight and overflow rollback; host mocks only')
    return 0


if __name__=='__main__':raise SystemExit(main())
