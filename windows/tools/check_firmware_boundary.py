#!/usr/bin/env python3
"""Run actual firmware reader and lifecycle bodies with host-only NT boundaries."""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def function(source, declaration):
    start = source.index(declaration)
    opening = source.index('{', start)
    depth = 1
    end = opening + 1
    while depth:
        if source[end] == '{':
            depth += 1
        elif source[end] == '}':
            depth -= 1
        end += 1
    return source[start:end]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--report', type=Path, default=ROOT/'target/firmware-boundary/result.json')
    args = parser.parse_args()
    nt = (ROOT/'kernel-wddm/src/nt.rs').read_text()
    data = ['use core::ffi::c_void;']
    for name in ('NtStatusRaw', 'Handle', 'Pvoid'):
        data.append(re.search(r'pub type '+name+r'\b.*?;', nt, re.S)[0])
    for name in ('DRIVER_DIRECTORY_IMAGE', 'FILE_ATTRIBUTE_NORMAL', 'FILE_NON_DIRECTORY_FILE', 'FILE_OPEN',
                 'FILE_SHARE_READ', 'FILE_STANDARD_INFORMATION_CLASS', 'FILE_SYNCHRONOUS_IO_NONALERT',
                 'GENERIC_READ', 'NVWIN_POOL_TAG', 'OBJ_CASE_INSENSITIVE', 'OBJ_KERNEL_HANDLE', 'POOL_FLAG_NON_PAGED'):
        data.append(re.search(r'pub const '+name+r'\b.*?;', nt, re.S)[0])
    for name in ('UnicodeString', 'ObjectAttributes', 'IoStatusBlock', 'FileStandardInformation'):
        data.append(re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct '+name+r'\s*\{.*?\n\})', nt, re.S)[1])
    data.append(function(nt, 'impl UnicodeString'))
    entry = function((ROOT/'kernel-wddm/src/lib.rs').read_text(), 'extern "system" fn DriverEntry(')
    unload = function((ROOT/'kernel-wddm/src/dxgk.rs').read_text(), 'unsafe extern "system" fn dxgk_ddi_unload(')
    harness = (ROOT/'tools/firmware_boundary_tests.rs').read_text()
    source = (ROOT/'kernel-wddm/src/firmware.rs').read_text()
    with tempfile.TemporaryDirectory(prefix='nvwin-firmware-boundary-') as directory:
        temp = Path(directory)
        (temp/'src').mkdir()
        (temp/'src/support').mkdir()
        for name in ('ada_artifacts.rs','boot_artifacts.rs','gsp_elf.rs'):
            shutil.copyfile(ROOT/'src/nvidia/tests/support'/name,temp/'src/support'/name)
        (temp/'Cargo.toml').write_text('[package]\nname="nvwin-firmware-boundary"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'
            +f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"),ensure_ascii=False)}}}\n'
            +f'nv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"),ensure_ascii=False)}}}\n')
        (temp/'src/nt_data.rs').write_text('\n'.join(data))
        (temp/'src/lifecycle.rs').write_text('#[allow(non_snake_case)]\n'+entry+'\n'+unload)
        fixture=(ROOT/'src/nvidia/tests/fwsec_preparation.rs').read_text()
        (temp/'src/rom_fixture.rs').write_text('\n'.join(function(fixture, 'fn '+name+'(') for name in ('w16','w32','rom','executable_fixture')))
        (temp/'src/firmware.rs').write_text(source+'\n'+(ROOT/'tools/firmware_board_tests.rs').read_text())
        dxgk = (ROOT/'kernel-wddm/src/dxgk.rs').read_text()
        interface = '''use crate::nt::{Handle,Pvoid,NtStatusRaw};
use core::mem::size_of;
use nv_win_abi::wddm::{is_supported_dxgk_interface_version,DxgkArgCbNotifyInterruptData};
pub struct DxgkDeviceInfo;
#[repr(C)]
''' + function(dxgk, 'pub struct DxgkInterface {') + '\n' + function(dxgk,'impl DxgkInterface {')
        (temp/'src/board_interface.rs').write_text(interface)
        shutil.copyfile(ROOT/'kernel-wddm/src/laptop_boot.rs',temp/'src/laptop_boot.rs')
        module = 'mod laptop_boot; mod firmware; mod board_interface;\n'
        (temp/'src/lib.rs').write_text(module+harness)
        cargo=['cargo','+1.100.1','test','--offline','--manifest-path',str(temp/'Cargo.toml'),'--lib']
        suite=subprocess.run(cargo+['--','--test-threads=1'],cwd=ROOT,text=True,stdout=subprocess.PIPE)
        print(suite.stdout)
        suite.check_returncode()
        count=re.search(r'test result: ok\. (\d+) passed; 0 failed; 0 ignored;',suite.stdout)
        if not count or int(count[1]) < 26:
            raise SystemExit('Missing firmware boundary tests')
        cases=[
            ('if iosb.information != total_len {','tests::short_or_inconsistent_reads_are_rejected'),
            ('|| info.end_of_file as u64 > budget as u64','tests::aggregate_bundle_budget_is_checked_before_the_next_allocation'),
            ('if actual != *pin {','tests::reject_swapped_booters_and_changed_files'),
            ('if count != pin.length {','firmware::board_tests::rom_read_and_hash_failures_unwind_and_retry'),
            ('if hash(bytes).map_err(PinError::RomHash)? != pin.sha256 {','firmware::board_tests::pinned_malformed_rom_or_wrong_engine_still_fails'),
        ]
        combined=(temp/'src/firmware.rs').read_text()
        for guard,name in cases:
            if source.count(guard)!=1:
                raise SystemExit('Ambiguous firmware guard: '+guard)
            replacement='if false {' if guard.startswith('if ') else '|| false'
            (temp/'src/firmware.rs').write_text(combined.replace(guard,replacement,1))
            negative=subprocess.run(cargo+[name,'--','--exact','--test-threads=1'],cwd=ROOT,text=True,capture_output=True)
            if negative.returncode==0 or name+' ... FAILED' not in negative.stdout:
                raise SystemExit('Undetected firmware regression: '+guard+'\n'+negative.stdout+negative.stderr)
        # A borrowed FWSEC plan must never escape the owner of the ROM snapshot.
        (temp/'src/firmware.rs').write_text(combined+"""
fn escape_snapshot<'a>(snapshot: LaptopFirmware<'a>) -> FwsecV3Plan<'a> {
    snapshot.restore_plan(0).unwrap()
}
""")
        rejected=subprocess.run(cargo+['--no-run'],cwd=ROOT,text=True,capture_output=True)
        if rejected.returncode==0 or 'error[E0515]' not in rejected.stderr or 'snapshot' not in rejected.stderr:
            raise SystemExit('ROM owner lifetime rejection missing: '+rejected.stderr)
        (temp/'src/firmware.rs').write_text(combined+"""
fn escape_attempt<'a>(snapshot: LaptopFirmware<'a>, fuses:AdaSignatureFuses) -> crate::laptop_boot::LaptopBootPlan<'a> {
    snapshot.boot_plan(fuses,false,0).unwrap()
}
""")
        rejected=subprocess.run(cargo+['--no-run'],cwd=ROOT,text=True,capture_output=True)
        if rejected.returncode==0 or 'error[E0515]' not in rejected.stderr or 'snapshot' not in rejected.stderr:
            raise SystemExit('Boot attempt lifetime rejection missing: '+rejected.stderr)
    report={'passed':True,'host_firmware_tests':int(count[1]),'negative_regression_checks':len(cases),
            'compiler_rejections':['FWSEC plan outlives ROM snapshot (E0515)','boot attempt outlives snapshot (E0515)'],
            'scope':'actual firmware reader and extracted DriverEntry/unload bodies; mocked NT files/pool/directory and miniport initialization; mock PCI and expansion ROM, synthetic pins, host SHA-256, no kernel/GPU execution',
            'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in
               ('kernel-wddm/src/laptop_boot.rs','kernel-wddm/src/firmware.rs','kernel-wddm/src/nt.rs','kernel-wddm/src/lib.rs','kernel-wddm/src/dxgk.rs',
                'tools/firmware_boundary_tests.rs','tools/firmware_board_tests.rs','src/nvidia/tests/fwsec_preparation.rs','src/nvidia/src/hardware.rs','src/common/abi/src/wddm.rs','tools/check_firmware_boundary.py',
                'src/nvidia/src/gpu/gsp_boot.rs','src/nvidia/src/gpu/ada_artifacts.rs','src/nvidia/src/gpu/boot_artifacts.rs',
                'src/nvidia/src/gpu/fwsec.rs','src/nvidia/src/gpu/gsp_image.rs','src/nvidia/src/gpu/gsp_payload.rs','src/nvidia/src/gpu/ada_wpr.rs',
                'src/nvidia/tests/support/ada_artifacts.rs','src/nvidia/tests/support/boot_artifacts.rs','src/nvidia/tests/support/gsp_elf.rs')}}
    args.report.parent.mkdir(parents=True,exist_ok=True)
    args.report.write_text(json.dumps(report,indent=2)+'\n')
    print(f'PASS: {count[1]} firmware tests, {len(cases)} mutations, two lifetime rejections, host mocks only')
    return 0


if __name__=='__main__':
    raise SystemExit(main())
