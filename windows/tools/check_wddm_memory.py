#!/usr/bin/env python3
"""Execute actual WDDM memory ownership code with host-only Dxgkrnl mocks."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--report', type=Path, default=ROOT/'target/wddm-memory/result.json')
    args = parser.parse_args()
    source = (ROOT/'kernel-wddm/src/wddm_memory.rs').read_text()
    harness = (ROOT/'tools/wddm_memory_boundary_tests.rs').read_text()
    nt=(ROOT/'kernel-wddm/src/nt.rs').read_text()
    aliases='use core::ffi::c_void;\n'+'\n'.join(re.search(r'pub type '+name+r'\b.*?;',nt)[0] for name in ('Handle','Pvoid','NtStatusRaw'))
    with tempfile.TemporaryDirectory(prefix='nvwin-wddm-memory-') as directory:
        temp = Path(directory)
        (temp/'src').mkdir()
        (temp/'src/nt_aliases.rs').write_text(aliases)
        (temp/'Cargo.toml').write_text('[package]\nname="wddm-memory-boundary"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
            + f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\n'
            + f'nv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n')
        module = f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/wddm_memory.rs"))}] mod memory;\n'
        binding = 'use memory as wddm_memory;\n'+f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/wddm_interface.rs"))}] mod interface;\n'
        module+=binding
        (temp/'src/lib.rs').write_text(module+harness)
        command=['cargo','+1.100.1','test','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib']
        subprocess.run(command+['--','--test-threads=1'],cwd=ROOT,check=True)
        # Keep failures outside extern callbacks, so the intended assertion fails
        # normally rather than accepting an unrelated FFI panic/abort.
        mutations=[]
        head, tail=source.split('pub unsafe fn storage(&self)',1)
        if '.add(self.data_offset)' not in tail: raise SystemExit('CPU view mutation no longer identifies the accessor')
        mutations.append(head+'pub unsafe fn storage(&self)'+tail.replace('.add(self.data_offset)','.add(0)',1))
        logical='(page as u64).checked_mul(4096)'
        if source.count(logical)!=1: raise SystemExit('Logical address mutation no longer identifies the ADL conversion')
        mutations.append(source.replace(logical,'0x1000_0000_u64.checked_add(index as u64 * 4096)',1))
        name='logical_adl_addresses_are_used_instead_of_cpu_physical_addresses'
        for mutated in mutations:
            (temp/'src/regression.rs').write_text(mutated)
            (temp/'src/lib.rs').write_text('#[path="regression.rs"] mod memory;\n'+binding+harness)
            negative=subprocess.run(command+[name,'--','--exact','--test-threads=1'],cwd=ROOT,text=True,capture_output=True)
            if negative.returncode==0 or name+' ... FAILED' not in negative.stdout:
                raise SystemExit('Targeted WDDM memory negative check did not fail at runtime:\n'+negative.stdout+negative.stderr)
        interface_source=(ROOT/'kernel-wddm/src/wddm_interface.rs').read_text()
        guard='header.size as usize > available_bytes'
        if interface_source.count(guard)!=1: raise SystemExit('Interface extent mutation no longer identifies the supplied-length check')
        (temp/'src/interface_regression.rs').write_text(interface_source.replace(guard,'false',1))
        original_module=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/wddm_memory.rs"))}] mod memory;\n'
        (temp/'src/lib.rs').write_text(original_module+'use memory as wddm_memory;\n#[path="interface_regression.rs"] mod interface;\n'+harness)
        name='advertised_size_does_not_override_supplied_buffer_length'
        negative=subprocess.run(command+[name,'--','--exact','--test-threads=1'],cwd=ROOT,text=True,capture_output=True)
        if negative.returncode==0 or name+' ... FAILED' not in negative.stdout:
            raise SystemExit('Interface supplied-length negative check did not fail at runtime:\n'+negative.stdout+negative.stderr)
    report={'passed':True,'host_memory_tests':10,'negative_regression_checks':3,
        'scope':'actual WDDM memory object/CPU-view/ADL wrapper; mocked Dxgkrnl only; no Windows kernel, DMA or GPU execution',
        'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in
            ('kernel-wddm/src/wddm_memory.rs','kernel-wddm/src/wddm_interface.rs','kernel-wddm/src/dxgk.rs','kernel-wddm/src/lib.rs','kernel-wddm/src/nt.rs',
             'src/nvidia/src/gpu/gsp_boot.rs','tools/wddm_memory_boundary_tests.rs','tools/check_wddm_memory.py')}}
    args.report.parent.mkdir(parents=True,exist_ok=True)
    args.report.write_text(json.dumps(report,indent=2)+'\n')
    print('PASS: 10 WDDM memory/interface host tests; CPU-view, logical-address and supplied-length regressions detected; no Windows/GPU execution')
    return 0


if __name__=='__main__':
    raise SystemExit(main())
