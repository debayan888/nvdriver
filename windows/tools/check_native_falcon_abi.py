#!/usr/bin/env python3
"""Check actual NT timer machine ABI and mapped-register ordering against WDK x64."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from check_wdk_callback_layout import contents
ROOT=Path(__file__).resolve().parents[1]

def function(text,name):
    m=re.search(r'^define[^\n]*@'+name+r'\([^\n]*\)[^\n]*\{\n(.*?)^}',text,re.M|re.S)
    if not m:raise ValueError('LLVM probe missing '+name)
    return m[1]
def shape(text,name):
    m=re.search(r'^declare[^\n]*?\b(i64|void) @'+name+r'\(([^)]*)\)',text,re.M)
    if not m:raise ValueError('LLVM native declaration missing '+name)
    return [m[1]]+re.findall(r'\b(ptr|i32|i64)\b',m[2])

def main()->int:
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--wdk-include',type=Path,required=True);p.add_argument('--sdk-include',type=Path,required=True);p.add_argument('--clang',default='clang');a=p.parse_args()
    wdk=a.wdk_include.resolve();sdk=a.sdk_include.resolve();nt=(ROOT/'kernel-wddm/src/nt.rs').read_text()
    declarations=['use core::ffi::c_void;','pub type Pvoid=*mut c_void;']
    for name in ['CmPartialResourceDescriptor','CmPartialResourceList','CmFullResourceDescriptor','CmResourceList']:
        declarations.append(re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct '+name+r'\s*\{.*?\n\})',nt,re.S)[1])
    for name in ['CM_RESOURCE_TYPE_MEMORY','CM_RESOURCE_TYPE_MEMORY_LARGE','PAGE_NOCACHE','PAGE_READWRITE']:
        declarations.append(re.search(r'pub const '+name+r'\b.*?;',nt,re.S)[0])
    declarations.append('unsafe extern "system" {'+'\n'.join(re.search(r'pub fn '+name+r'\b.*?;',nt,re.S)[0] for name in ['MmMapIoSpaceEx','MmUnmapIoSpace','KeQueryPerformanceCounter','KeStallExecutionProcessor'])+'}')
    code='#![no_std]\nmod nt {'+'\n'.join(declarations)+'}\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/pci.rs"))}] mod pci;\n'
    code+=r'''
#[unsafe(no_mangle)]pub unsafe extern "system" fn qpc(f:*mut i64)->i64{unsafe{nt::KeQueryPerformanceCounter(f)}}
#[unsafe(no_mangle)]pub extern "system" fn stall(us:u32){unsafe{nt::KeStallExecutionProcessor(us)}}
#[unsafe(no_mangle)]pub unsafe extern "system" fn read_checked(m:*const pci::MappedBar0,r:u32)->u32{unsafe{&*m}.read32_checked(r).unwrap_or(0)}
#[unsafe(no_mangle)]pub unsafe extern "system" fn write_checked(m:*mut pci::MappedBar0,r:u32,v:u32)->u32{unsafe{&mut *m}.write32_checked(r,v).err().map_or(0,|e|e.0)}
#[used]#[unsafe(no_mangle)]pub static scalar_facts:[u64;3]=[core::mem::size_of::<i64>() as u64,core::mem::align_of::<i64>() as u64,0];
'''
    c=r'''
#include <ntddk.h>
__declspec(noinline) LONGLONG qpc(LARGE_INTEGER *f){return KeQueryPerformanceCounter(f).QuadPart;}
__declspec(noinline) void stall(ULONG us){KeStallExecutionProcessor(us);}
__declspec(noinline) ULONG read_native(volatile ULONG*r){return READ_REGISTER_ULONG(r);}
__declspec(noinline) void write_native(volatile ULONG*r,ULONG v){WRITE_REGISTER_ULONG(r,v);}
const unsigned long long scalar_facts[]={sizeof(LARGE_INTEGER),__alignof(LARGE_INTEGER),__builtin_offsetof(LARGE_INTEGER,QuadPart)};
'''
    env=os.environ.copy();env.pop('RUSTFLAGS',None);env.pop('CARGO_ENCODED_RUSTFLAGS',None);env['CARGO_TARGET_DIR']=str(ROOT/'target/native-falcon-abi')
    with tempfile.TemporaryDirectory(prefix='nvwin-native-falcon-abi-') as directory:
        temp=Path(directory);(temp/'src').mkdir();(temp/'src/lib.rs').write_text(code);(temp/'probe.c').write_text(c)
        overlay={'version':0,'case-sensitive':False,'roots':[{'type':'directory','name':str(root),'contents':contents(root)} for root in [wdk,sdk]]};(temp/'overlay.json').write_text(json.dumps(overlay))
        cmd=[a.clang,'--target=x86_64-pc-windows-msvc','-O2','-fms-extensions','-fms-compatibility','-D_AMD64_','-D_KERNEL_MODE','-ivfsoverlay',str(temp/'overlay.json')]
        for include in [wdk/'km',wdk/'shared',wdk/'km/crt',sdk/'shared',sdk/'um',sdk/'ucrt']:cmd+=['-I',str(include)]
        built=subprocess.run(cmd+['-S','-emit-llvm',str(temp/'probe.c'),'-o',str(temp/'c.ll')],capture_output=True,text=True)
        if built.returncode:raise ValueError(built.stderr)
        manifest='[package]\nname="native-falcon-abi"\nversion="0.0.0"\nedition="2024"\n[lib]\ncrate-type=["rlib"]\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\nnv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n[profile.release]\ncodegen-units=1\n'
        (temp/'Cargo.toml').write_text(manifest)
        compiled=subprocess.run(['cargo','+1.100.1','rustc','--offline','--release','--target','x86_64-pc-windows-msvc','--manifest-path',str(temp/'Cargo.toml'),'--','--emit=llvm-ir='+str(temp/'rust.ll')],env=env,cwd=ROOT,capture_output=True,text=True)
        if compiled.returncode:raise ValueError(compiled.stderr)
        rust=(temp/'rust.ll').read_text();native=(temp/'c.ll').read_text();signatures={name:shape(rust,name) for name in ['KeQueryPerformanceCounter','KeStallExecutionProcessor']}
        for name,actual in signatures.items():
            if actual!=shape(native,name):raise ValueError('Native/Rust machine ABI differs: '+name)
        if signatures!={'KeQueryPerformanceCounter':['i64','ptr'],'KeStallExecutionProcessor':['void','i32']}:raise ValueError('Review changed timer ABI')
        c_values=[int(v) for v in re.findall(r'i64 (\d+)',re.search(r'@scalar_facts\s*=.*?\[3 x i64\]\s*\[(.*?)\]',native,re.S)[1])]
        raw=re.search(r'@scalar_facts\s*=.*?c"(.*?)"',rust)[1];data=bytearray();index=0
        while index<len(raw):
            if raw[index]=='\\':data.append(int(raw[index+1:index+3],16));index+=3
            else:data.append(ord(raw[index]));index+=1
        rust_values=[int.from_bytes(data[i:i+8],'little') for i in range(0,len(data),8)]
        if len(data)!=24 or c_values!=rust_values or rust_values!=[8,8,0]:raise ValueError('LARGE_INTEGER / i64 scalar facts differ')
        read_c=function(native,'read_native');write_c=function(native,'write_native');read_r=function(rust,'read_checked');write_r=function(rust,'write_checked')
        if 'fence syncscope("singlethread") seq_cst' not in read_c or read_c.index('fence syncscope')>read_c.index('load volatile i32'):raise ValueError('WDK compiler-read barrier changed')
        if 'fence syncscope("singlethread") seq_cst' not in read_r or read_r.index('fence syncscope')>read_r.index('load volatile i32'):raise ValueError('Rust read is missing its preceding compiler fence')
        if 'fence seq_cst' not in write_c or write_c.index('store volatile i32')>write_c.index('fence seq_cst'):raise ValueError('WDK post-store FastFence changed')
        if 'fence seq_cst' not in write_r or write_r.index('store volatile i32')>write_r.index('fence seq_cst'):raise ValueError('Rust write is missing its following full fence')
    names=['kernel-wddm/src/nt.rs','kernel-wddm/src/pci.rs','tools/check_native_falcon_abi.py','tools/check_wdk_callback_layout.py']
    report={'passed':True,'target':'x86_64-pc-windows-msvc','timer_machine_signatures':signatures,'layout_facts':3,'barrier_order_checks':4,
        'scope':'actual Rust NT declarations/PCI methods and complete WDK x64 headers compiled to LLVM; selected machine ABI and instruction ordering only; no Windows/IRQL/device ownership proof',
        'reference_sha256':{str(path):hashlib.sha256(path.read_bytes()).hexdigest() for path in [wdk/'km/wdm.h']},'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in names}}
    print(json.dumps(report,indent=2));return 0
if __name__=='__main__':raise SystemExit(main())
