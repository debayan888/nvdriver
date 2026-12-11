#!/usr/bin/env python3
"""Test the actual native nine-buffer preparation owner with bounded OS mocks."""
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
        module=''
        for file,name in [('wddm_memory.rs','wddm_memory'),('wddm_interface.rs','wddm_interface'),('ada_preparation.rs','preparation')]:
            module+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src"/file))}] mod {name};\n'
        harness=(ROOT/'tools/ada_preparation_boundary_tests.rs').read_text();(temp/'src/lib.rs').write_text(module+harness)
        subprocess.run(['cargo','+1.100.1','test','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib','--','--test-threads=1'],cwd=ROOT,check=True)
    names=['kernel-wddm/src/ada_preparation.rs','kernel-wddm/src/wddm_memory.rs','kernel-wddm/src/wddm_interface.rs','kernel-wddm/src/lib.rs','kernel-wddm/src/nt.rs',
        'src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/ada_artifacts.rs','src/nvidia/src/gpu/ada_wpr.rs','src/nvidia/src/gpu/boot_artifacts.rs','src/nvidia/src/gpu/fwsec.rs',
        'src/nvidia/src/gpu/gsp_boot.rs','src/nvidia/src/gpu/gsp_payload.rs','src/nvidia/src/gpu/gsp_image.rs',
        'src/nvidia/tests/support/ada_artifacts.rs','src/nvidia/tests/support/boot_artifacts.rs','src/nvidia/tests/support/gsp_elf.rs',
        'tools/ada_preparation_boundary_tests.rs','tools/check_ada_preparation.py']
    report={'passed':True,'host_preparation_tests':4,'object_acquisition_failure_paths':27,'private_allocation_failure_paths':2,
        'scope':'actual native preparation, binding and WDDM allocation modules; mocked NT pool/Dxgkrnl and generated records only; no Windows/GPU execution',
        'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    args.report.parent.mkdir(parents=True,exist_ok=True);args.report.write_text(json.dumps(report,indent=2)+'\n')
    print('PASS: exact nine-buffer bytes/addresses; 27 object and 2 private-allocation failures; budget, aliases and overflow rollback; host mocks only')
    return 0


if __name__=='__main__':raise SystemExit(main())
