#!/usr/bin/env python3
"""Compile actual Rust and complete WDK definitions for WDDM memory ABI facts.

Uses external SDK/WDK headers and Windows x64 compilation only. Does not execute
Windows, allocate GPU memory, copy reference headers or infer runtime contracts.
"""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
from check_wdk_callback_layout import contents, compile_rust_layouts

ROOT=Path(__file__).resolve().parents[1]
TYPES={
 'CreateMemoryArgs':('DXGKARGCB_CREATE_PHYSICAL_MEMORY_OBJECT',{'adapter':'hAdapter','size':'Size','context':'Context','memory_type':'Type','cache_type':'CacheType','properties':'Mdl','physical_object':'hPhysicalMemoryObject','adapter_object':'hAdapterMemoryObject'}),
 'DestroyMemoryArgs':('DXGKARGCB_DESTROY_PHYSICAL_MEMORY_OBJECT',{'physical_object':'hPhysicalMemoryObject','adapter_object':'hAdapterMemoryObject'}),
 'CloseAdapterArgs':('DXGKARGCB_CLOSE_PHYSICAL_MEMORY_OBJECT',{'adapter_object':'hAdapterMemoryObject'}),
 'MapMemoryArgs':('DXGKARGCB_MAP_PHYSICAL_MEMORY',{'physical_object':'hPhysicalMemoryObject','access_mode':'AccessMode','offset':'Offset','size':'Size','mapped_address':'pMappedAddress'}),
 'UnmapMemoryArgs':('DXGKARGCB_UNMAP_PHYSICAL_MEMORY',{'physical_object':'hPhysicalMemoryObject','base_address':'pBaseAddress','size':'Size'}),
 'AllocateAdlArgs':('DXGKARGCB_ALLOCATE_ADL',{'adapter_object':'hAdapterMemoryObject','offset':'Offset','size':'Size','flags':'Flags','adl':'pAdl'}),
 'FreeAdlArgs':('DXGKARGCB_FREE_ADL',{'adapter_object':'hAdapterMemoryObject','adl':'pAdl'}),
 'AddressDescriptorList':('DXGK_ADL',{'page_count':'PageCount','flags':'Flags','page_data':'BasePageNumber'}),
}
CALLBACKS={'create':'DXGKCB_CREATEPHYSICALMEMORYOBJECT','destroy':'DXGKCB_DESTROYPHYSICALMEMORYOBJECT',
 'map':'DXGKCB_MAPPHYSICALMEMORY','unmap':'DXGKCB_UNMAPPHYSICALMEMORY',
 'allocate_adl':'DXGKCB_ALLOCATEADL','free_adl':'DXGKCB_FREEADL','close_adapter':'DXGKCB_CLOSEPHYSICALMEMORYOBJECT'}


def digest(path): return hashlib.sha256(path.read_bytes()).hexdigest()


def main()->int:
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--wdk-include',type=Path,required=True)
    parser.add_argument('--sdk-include',type=Path,required=True)
    parser.add_argument('--clang',default='clang')
    args=parser.parse_args();wdk=args.wdk_include.resolve();sdk=args.sdk_include.resolve()
    source=(ROOT/'kernel-wddm/src/wddm_memory.rs').read_text()
    nt=(ROOT/'kernel-wddm/src/nt.rs').read_text()
    aliases='use core::ffi::c_void;\n'+'\n'.join(re.search(r'pub type '+name+r'\b.*?;',nt)[0] for name in ('Handle','Pvoid','NtStatusRaw'))
    if re.sub(r'\s+','',re.search(r'pub type NtStatusRaw\b.*?;',nt)[0])!='pubtypeNtStatusRaw=i32;':
        raise SystemExit('Recheck NTSTATUS machine ABI: expected signed 32-bit')
    declarations=[aliases];facts=[];expressions=[]
    def fact(name,native,rust): facts.append((name,native));expressions.append('('+rust+') as u64')
    for rust,(native,fields) in TYPES.items():
        match=re.search(r'#\[repr\(C\)\]\s*pub struct '+rust+r'\s*\{.*?\n\}',source,re.S)
        if not match: raise SystemExit('Actual Rust declaration not found: '+rust)
        declarations.append(match[0])
        for label,operation,cexpr in [('size','size_of','sizeof('+native+')'),('alignment','align_of','__alignof('+native+')')]:
            fact(rust+'.'+label,cexpr,f'core::mem::{operation}::<{rust}>()')
        for field,mapped in fields.items():
            fact(rust+'.'+field,f'__builtin_offsetof({native},{mapped})',f'core::mem::offset_of!({rust},{field})')
    interface=(ROOT/'kernel-wddm/src/wddm_interface.rs').read_text()
    prefix_fields={
        'NativeInterfaceHeader':{'size':'Size','version':'Version','device_handle':'DeviceHandle'},
        'MemoryInterfacePrefix':{'header':'Size','before_memory':'DxgkCbEvalAcpiMethod',
            'create':'DxgkCbCreatePhysicalMemoryObject','destroy':'DxgkCbDestroyPhysicalMemoryObject',
            'map':'DxgkCbMapPhysicalMemory','unmap':'DxgkCbUnmapPhysicalMemory',
            'allocate_adl':'DxgkCbAllocateAdl','free_adl':'DxgkCbFreeAdl',
            'open_adapter':'DxgkCbOpenPhysicalMemoryObject','close_adapter':'DxgkCbClosePhysicalMemoryObject'}}
    for kind,fields in prefix_fields.items():
        match=re.search(r'#\[repr\(C\)\]\s*(?:#\[[^\n]+\]\s*)*pub struct '+kind+r'\s*\{.*?\n\}',interface,re.S)
        if not match: raise SystemExit('Actual interface-prefix declaration missing: '+kind)
        declarations.append(match[0])
        native_size='__builtin_offsetof(DXGKRNL_INTERFACE,DxgkCbEvalAcpiMethod)' if kind=='NativeInterfaceHeader' else '__builtin_offsetof(DXGKRNL_INTERFACE,DxgkCbClosePhysicalMemoryObject)+sizeof(((DXGKRNL_INTERFACE*)0)->DxgkCbClosePhysicalMemoryObject)'
        fact(kind+'.size',native_size,f'core::mem::size_of::<{kind}>()')
        fact(kind+'.alignment','__alignof(DXGKRNL_INTERFACE)',f'core::mem::align_of::<{kind}>()')
        for field,native in fields.items():
            fact(kind+'.'+field,f'__builtin_offsetof(DXGKRNL_INTERFACE,{native})',f'core::mem::offset_of!({kind},{field})')
    fact('MemoryInterfacePrefix.preceding_slot_bytes','__builtin_offsetof(DXGKRNL_INTERFACE,DxgkCbCreatePhysicalMemoryObject)-__builtin_offsetof(DXGKRNL_INTERFACE,DxgkCbEvalAcpiMethod)','core::mem::size_of::<[Pvoid;60]>()')
    abi=(ROOT/'src/common/abi/src/wddm.rs').read_text()
    for suffix in ('3_0','3_1','3_2'):
        name='DXGKDDI_INTERFACE_VERSION_WDDM'+suffix
        definition=re.search(r'pub const '+name+r'\b.*?;',abi)
        if not definition: raise SystemExit('Negotiated interface version missing: '+name)
        declarations.append(definition[0]);fact(name,name,name)
    for word,member in enumerate(['LowAddress','HighAddress','SkipBytes','Flags']):
        fact('CreateMemoryArgs.properties.'+member,'__builtin_offsetof(DXGKARGCB_CREATE_PHYSICAL_MEMORY_OBJECT,Mdl.'+member+')',f'core::mem::offset_of!(CreateMemoryArgs,properties)+{word*8}')
    fact('ADL.scatter_union','__builtin_offsetof(DXGK_ADL,Pages)','core::mem::offset_of!(AddressDescriptorList,page_data)')
    constants={'PHYSICAL_MEMORY_MDL':'DXGK_PHYSICAL_MEMORY_TYPE_MDL','PHYSICAL_MEMORY_CONTIGUOUS':'DXGK_PHYSICAL_MEMORY_TYPE_CONTIGUOUS_MEMORY',
        'ACCESS_KERNEL_MODE':'DXGK_ACCESS_MODE_KERNEL_MODE','MM_FULLY_REQUIRED':'MM_ALLOCATE_FULLY_REQUIRED'}
    for name in [*constants,'ADL_REQUIRE_CONTIGUOUS','ADL_PREFER_CONTIGUOUS','ADL_CONTIGUOUS']:
        match=re.search(r'pub const '+name+r'\b.*?;',source)
        if not match: raise SystemExit('Actual Rust constant missing: '+name)
        declarations.append(match[0])
        if name in constants: fact(name,constants[name],name)
    cache=re.search(r'#\[repr\(u32\)\]\s*pub enum CachePolicy\s*\{.*?\n\}',source,re.S)
    if not cache: raise SystemExit('Cache policy representation missing')
    declarations.append(cache[0])
    for rust,native in [('NonCached','NON_CACHED'),('Cached','CACHED'),('WriteCombined','WRITE_COMBINED')]:
        fact('CachePolicy.'+rust,'DXGK_MEMORY_CACHING_TYPE_'+native,'CachePolicy::'+rust)
    expected=compile_rust_layouts('\n'.join(declarations),expressions)
    checks=[(name,cexpr,value) for (name,cexpr),value in zip(facts,expected)]
    signatures=re.search(r'pub struct MemoryCallbacks\s*\{(.*?)\n\}',source,re.S)[1]
    for name,native in CALLBACKS.items():
        match=re.search(r'pub '+name+r':\s*Option<unsafe extern "system" fn\((.*?)\)(?:\s*->\s*(\w+))?>',signatures,re.S)
        if not match: raise SystemExit('Actual callback signature missing: '+name)
        parameters=[]
        for parameter in match[1].split(','):
            parameter=parameter.strip()
            if not parameter: continue
            pointer=re.fullmatch(r'\*(mut|const)\s+(\w+)',parameter)
            if not pointer or pointer[2] not in TYPES: raise SystemExit('Unexpected callback parameter: '+parameter)
            parameters.append(('const ' if pointer[1]=='const' else '')+TYPES[pointer[2]][0]+' *')
        result='NTSTATUS' if match[2]=='NtStatusRaw' else 'void' if match[2] is None else None
        if result is None: raise SystemExit('Unexpected callback result: '+str(match[2]))
        checks.append(('callback.'+name,f'__builtin_types_compatible_p({native},{result} (__stdcall *)('+','.join(parameters)+'))',1))
    checks.append(('reject_legacy_adapter_argument','__builtin_types_compatible_p(DXGKCB_CREATEPHYSICALMEMORYOBJECT,NTSTATUS (__stdcall *)(HANDLE,DXGKARGCB_CREATE_PHYSICAL_MEMORY_OBJECT *))',0))
    code='#include <ntddk.h>\n#include <dispmprt.h>\nconst unsigned long long nvwin_memory_values[]={\n'+',\n'.join(expression for _,expression,_ in checks)+'\n};\n'
    code+='unsigned nvwin_require_flag(void){DXGKARGCB_ALLOCATE_ADL a={0};a.Flags.RequireContiguous=1;return a.Flags.Value;}\n'
    code+='unsigned nvwin_prefer_flag(void){DXGKARGCB_ALLOCATE_ADL a={0};a.Flags.PreferContiguous=1;return a.Flags.Value;}\n'
    code+='unsigned nvwin_contiguous_flag(void){DXGK_ADL a={0};a.Flags.Contiguous=1;return a.Flags.Value;}\n'
    flag_values=compile_rust_layouts('\n'.join(declarations),['ADL_REQUIRE_CONTIGUOUS as u64','ADL_PREFER_CONTIGUOUS as u64','ADL_CONTIGUOUS as u64'])
    with tempfile.TemporaryDirectory(prefix='nvwin-wddm-memory-layout-') as directory:
        temp=Path(directory);(temp/'probe.c').write_text(code)
        overlay={'version':0,'case-sensitive':False,'roots':[{'type':'directory','name':str(path),'contents':contents(path)} for path in (wdk,sdk)]}
        (temp/'overlay.json').write_text(json.dumps(overlay))
        command=[args.clang,'--target=x86_64-pc-windows-msvc','-fms-extensions','-fms-compatibility','-ivfsoverlay',str(temp/'overlay.json'),'-D_AMD64_','-D_KERNEL_MODE','-DDXGKDDI_INTERFACE_VERSION=DXGKDDI_INTERFACE_VERSION_WDDM3_2']
        for path in (wdk/'km',wdk/'shared',wdk/'km/crt',sdk/'shared',sdk/'um',sdk/'ucrt'): command+=['-I',str(path)]
        command+=['-O2','-S','-emit-llvm',str(temp/'probe.c'),'-o',str(temp/'probe.ll')]
        compiled=subprocess.run(command,capture_output=True,text=True)
        if compiled.returncode: raise SystemExit(compiled.stderr)
        llvm=(temp/'probe.ll').read_text()
        array=re.search(r'@nvwin_memory_values\s*=.*?\[\d+ x i64\]\s*\[(.*?)\]',llvm,re.S)
        if array is None: raise SystemExit('Native memory constants missing')
        values=[int(value) for value in re.findall(r'i64 (-?\d+)',array[1])]
        for name,port_value in zip(('require','prefer','contiguous'),flag_values):
            function=re.search(r'define[^\n]*@nvwin_'+name+r'_flag\([^)]*\).*?\{(.*?)\}',llvm,re.S)
            value=re.search(r'ret i32 (\d+)',function[1]) if function else None
            if value is None: raise SystemExit('Native flag compiler result missing: '+name)
            checks.append(('flag.'+name,'native bitfield assignment',port_value));values.append(int(value[1]))
    if len(values)!=len(checks): raise SystemExit('Incomplete native memory result')
    differences=[{'field':name,'rust':expected,'wdk':value} for (name,_,expected),value in zip(checks,values) if value!=expected]
    report={'passed':not differences,'target':'x86_64-pc-windows-msvc','checked_fields':len(checks),'callback_signatures':len(CALLBACKS),'negative_signature_checks':1,
        'header_warnings':compiled.stderr.count('warning:'),'differences':differences,
        'scope':'actual Rust declarations and complete external WDK headers; selected layout/constants/typed callbacks only; no runtime ownership, IRQL or Windows execution proof',
        'reference_sha256':{str(path):digest(path) for path in (wdk/'shared/d3dkmddi.h',wdk/'km/wdm.h',wdk/'km/dispmprt.h',sdk/'shared/d3dukmdt.h')},
        'source_sha256':{name:digest(ROOT/name) for name in ('kernel-wddm/src/wddm_memory.rs','kernel-wddm/src/wddm_interface.rs','kernel-wddm/src/nt.rs','src/common/abi/src/wddm.rs','tools/check_wddm_memory_layout.py','tools/check_wdk_callback_layout.py')},
        'facts':[{'field':name,'rust':expected,'wdk':value} for (name,_,expected),value in zip(checks,values)]}
    print(json.dumps(report,indent=2));return int(bool(differences))


if __name__=='__main__': raise SystemExit(main())
