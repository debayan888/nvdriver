#!/usr/bin/env python3
"""Test actual restricted native Falcon I/O, mapping and clock against host mocks."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]

def main()->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--report',type=Path,default=ROOT/'target/falcon-io/result.json')
    args=parser.parse_args();nt=(ROOT/'kernel-wddm/src/nt.rs').read_text();declarations=[]
    for name in ['CmPartialResourceDescriptor','CmPartialResourceList','CmFullResourceDescriptor','CmResourceList']:
        declarations.append(re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct '+name+r'\s*\{.*?\n\})',nt,re.S)[1])
    for name in ['CM_RESOURCE_TYPE_MEMORY','CM_RESOURCE_TYPE_MEMORY_LARGE','PAGE_NOCACHE','PAGE_READWRITE']:
        declarations.append(re.search(r'pub const '+name+r'\b.*?;',nt,re.S)[0])
    support=(ROOT/'tools/pci_boundary_tests.rs').read_text().split('#[cfg(test)]',1)[0]
    split=support.rindex('}')
    support=support[:split]+r'''
    pub unsafe extern "system" fn KeQueryPerformanceCounter(frequency:*mut i64)->i64 {
        let mut clock=crate::CLOCK.lock().unwrap();clock.queries+=1;
        if !frequency.is_null(){unsafe{frequency.write(clock.frequency)};}
        if let Some(value)=clock.responses.pop_front(){return value;}
        let value=clock.current;clock.current=clock.current.checked_add(clock.increment).unwrap();value
    }
    pub unsafe extern "system" fn KeStallExecutionProcessor(us:u32){crate::CLOCK.lock().unwrap().stalls.push(us);}
'''+support[split:]
    with tempfile.TemporaryDirectory(prefix='nvwin-falcon-io-') as directory:
        temp=Path(directory);(temp/'src').mkdir();(temp/'src/nt_data.rs').write_text('\n'.join(declarations))
        manifest='[package]\nname="falcon-io-boundary"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
        (temp/'Cargo.toml').write_text(manifest)
        harness=(ROOT/'tools/falcon_io_boundary_tests.rs').read_text()
        prefix=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/pci.rs"))}] mod pci;\n'
        normal=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/falcon_io.rs"))}] mod falcon_io;\n'
        (temp/'src/lib.rs').write_text(prefix+normal+support+harness)
        command=['cargo','+1.100.1','test','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib']
        subprocess.run(command+['--','--test-threads=1'],cwd=ROOT,check=True)
        source=(ROOT/'kernel-wddm/src/falcon_io.rs').read_text()
        for before,after,test in [('if !self.allowed(register, true)','if false && !self.allowed(register, true)','allowlist_and_latched_cancellation_exclude_other_engine_and_unsafe_controls'),('whole.checked_add(fraction)','whole.checked_add(0)','integer_time_scaling_matches_wide_reference_at_extremes_and_random_inputs')]:
            if source.count(before)!=1:raise ValueError('Negative site moved: '+before)
            (temp/'src/mutated.rs').write_text(source.replace(before,after,1))
            (temp/'src/lib.rs').write_text(prefix+'#[path="mutated.rs"] mod falcon_io;\n'+support+harness)
            negative=subprocess.run(command+[test,'--','--exact','--test-threads=1'],cwd=ROOT,capture_output=True,text=True)
            if negative.returncode==0 or test+' ... FAILED' not in negative.stdout:raise ValueError('Intended negative assertion was not reached: '+negative.stdout+negative.stderr)
    names=['kernel-wddm/src/falcon_io.rs','kernel-wddm/src/pci.rs','kernel-wddm/src/nt.rs','kernel-wddm/src/lib.rs','src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/falcon_reset.rs','tools/falcon_io_boundary_tests.rs','tools/check_falcon_io.py','tools/pci_boundary_tests.rs']
    report={'passed':True,'native_host_tests':5,'time_scaling_cases':100030,'negative_regression_checks':2,'scope':'actual native I/O/clock and PCI modules; ordinary RAM and NT mocks; no Windows/GPU execution','source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    args.report.parent.mkdir(parents=True,exist_ok=True);args.report.write_text(json.dumps(report,indent=2)+'\n');print('PASS: restricted native I/O, timing/cancellation and 100030 integer conversions; two negative regressions; host mocks only');return 0

if __name__=='__main__':raise SystemExit(main())
