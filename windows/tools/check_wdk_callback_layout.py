#!/usr/bin/env python3
"""Compile selected WDDM ABI facts from complete, external Microsoft headers.

Clang targets Windows x64 and emits constants; no Windows executable is run.
A case-insensitive VFS overlay preserves Windows include semantics on Linux.
No SDK declarations are copied into the driver repository.
"""
from __future__ import annotations
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]

def normalize(name):
    return name.replace('_', '').lower()

def contents(path):
    return [({'type':'directory','name':p.name,'contents':contents(p)} if p.is_dir()
             else {'type':'file','name':p.name,'external-contents':str(p)}) for p in path.iterdir()]


def argument_layouts(rust, headers):
    """Compile the actual Rust declarations for Windows; compare accessed fields.

    Prefix declarations deliberately do not claim full native size coverage.
    The temporary module has only the pointer alias used by these declarations.
    """
    prefixes = {'DxgkArgCreateContext', 'DxgkArgSetVidPnSourceAddress',
                'DxgkArgSetVidPnSourceAddressMpo3', 'DxgkArgCreateProcess',
                'DxgkArgBuildPagingBuffer'}
    aliases = {
        'DxgkStartInfo': 'DXGK_START_INFO',
        'DxgkChildStatus': 'DXGK_CHILD_STATUS',
        'DxgkDeviceDescriptor': 'DXGK_DEVICE_DESCRIPTOR',
        'DxgkArgSetVidPnSourceAddressMpo3': 'DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3',
    }
    fields = {
        'r#type': 'Type', 'input_data': 'pInputData', 'output_data': 'pOutputData',
        'hw_queue_progress_fence_cpu_va': 'HwQueueProgressFenceCPUVirtualAddress',
        'hw_queue_progress_fence_gpu_va': 'HwQueueProgressFenceGPUVirtualAddress',
        'dma_buffer_gpu_va': 'DmaBufferGpuVirtualAddress',
        'monitored_fence_gpu_va': 'MonitoredFenceGpuVa',
        'monitored_fence_cpu_va': 'MonitoredFenceCpuVa',
        'input_flags': 'InputFlags', 'output_flags': 'OutputFlags',
        'segment_id': 'Address.SegmentId', 'segment_offset': 'Address.SegmentOffset',
        'value': 'HotPlug.Connected',
    }
    declarations, comparisons, expressions = [], [], []
    for kind, body in re.findall(r'pub struct (Dxgk(?:Arg\w+|StartInfo|ChildStatus|DeviceDescriptor))\s*\{(.*?)\n\}', rust, re.S):
        ctype = aliases.get(kind, 'DXGKARG_' + kind.removeprefix('DxgkArg').upper())
        native = re.search(r'typedef struct _'+ctype+r'\s*\{(.*?)\}\s*'+ctype+r'\b', headers, re.S)
        if native is None:
            raise SystemExit(f'Native argument declaration missing: {ctype}')
        declarations.append(f'#[repr(C)] pub struct {kind} {{{body}\n}}')
        members = re.findall(r'\b(\w+)\s*(?:\[[^\]]*\])?\s*;', re.sub(r'//[^\n]*|/\*.*?\*/', '', native[1], flags=re.S))
        for field in re.findall(r'pub\s+(r#\w+|\w+)\s*:', body):
            if field.startswith('_pad'):
                continue
            # SegmentId is nested only in SETROOTPAGETABLE.
            mapped = fields.get(field) if field not in ('segment_id', 'segment_offset') or kind=='DxgkArgSetRootPageTable' else None
            if kind=='DxgkArgSubmitCommandToHwQueue' and field in ('hw_queue_progress_fence_cpu_va','hw_queue_progress_fence_gpu_va'):
                mapped = 'HwQueueProgressFenceCpuVa' if field.endswith('cpu_va') else 'HwQueueProgressFenceGpuVa'
            if mapped is None:
                mapped = next((n for n in members if normalize(n)==normalize(field)
                               or normalize(n)==('p'+normalize(field))), None)
            if mapped is None:
                raise SystemExit(f'Native argument field missing: {kind}.{field}')
            comparisons.append((f'{kind}.{field}',f'__builtin_offsetof({ctype}, {mapped})'))
            expressions.append(f'core::mem::offset_of!({kind}, {field}) as u64')
        if kind not in prefixes:
            for label, rust_expr, cexpr in [('size','size_of',f'sizeof({ctype})'), ('alignment','align_of',f'__alignof({ctype})')]:
                comparisons.append((f'{kind}.{label}',cexpr))
                expressions.append(f'core::mem::{rust_expr}::<{kind}>() as u64')
    if not declarations:
        raise SystemExit('No Rust argument declarations found')
    values = compile_rust_layouts('type Pvoid = *mut core::ffi::c_void;\n'+'\n'.join(declarations),expressions)
    return [(name,expr,value) for (name,expr),value in zip(comparisons,values)]


def compile_rust_layouts(declarations, expressions):
    code = '#![no_std]\n'+declarations
    code += f'\n#[no_mangle] pub static nvwin_rust_values: [u64; {len(expressions)}] = ['+','.join(expressions)+'];\n'
    with tempfile.TemporaryDirectory(prefix='nvwin-rust-layout-') as directory:
        temp = Path(directory)
        (temp/'probe.rs').write_text(code)
        subprocess.run(['rustc','--edition=2021','--crate-type=lib','--target=x86_64-pc-windows-msvc','--emit=llvm-ir',str(temp/'probe.rs'),'-o',str(temp/'probe.ll')],cwd=ROOT,check=True,capture_output=True,text=True)
        # Rust emits integer arrays as a byte string; decode LLVM's hex escapes.
        llvm = (temp/'probe.ll').read_text()
        raw = re.search(r'@nvwin_rust_values =.*?c"(.*?)"',llvm)
        if raw is None:
            raise SystemExit('Rust Windows-target layout constants missing')
        data = bytearray()
        i = 0
        while i < len(raw[1]):
            if raw[1][i]=='\\':
                data.append(int(raw[1][i+1:i+3],16)); i += 3
            else:
                data.append(ord(raw[1][i])); i += 1
        if len(data)!=8*len(expressions):
            raise SystemExit('Incomplete Rust layout constants')
        values = [int.from_bytes(data[i:i+8],'little') for i in range(0,len(data),8)]
    return values


def nt_layouts(nt):
    """Check the actual NT declarations, preserving packed representations."""
    types = {
        'UnicodeString': ('UNICODE_STRING',True),
        'ObjectAttributes': ('OBJECT_ATTRIBUTES',True),
        'IoStatusBlock': ('IO_STATUS_BLOCK',True),
        'FileStandardInformation': ('FILE_STANDARD_INFORMATION',True),
        'KEvent': ('KEVENT',True),
        'DriverObject': ('DRIVER_OBJECT',True),
        'DeviceObject': ('DEVICE_OBJECT',False),
        'IoStackLocation': ('IO_STACK_LOCATION',False),
        'Irp': ('IRP',False),
        'CmPartialResourceDescriptor': ('CM_PARTIAL_RESOURCE_DESCRIPTOR',True),
        'CmPartialResourceList': ('CM_PARTIAL_RESOURCE_LIST',True),
        'CmFullResourceDescriptor': ('CM_FULL_RESOURCE_DESCRIPTOR',True),
        'CmResourceList': ('CM_RESOURCE_LIST',True),
    }
    aliases = '\n'.join(re.search(r'pub (?:type|const) '+name+r'\b.*?;',nt,re.S)[0]
                        for name in ('NtStatusRaw','Handle','Pvoid','DriverDispatchFn','IRP_MJ_COUNT'))
    declarations = ['use core::ffi::c_void;',aliases]
    expressions, comparisons = [], []
    special = {
        'output_buffer_length':'Parameters.DeviceIoControl.OutputBufferLength',
        'input_buffer_length':'Parameters.DeviceIoControl.InputBufferLength',
        'io_control_code':'Parameters.DeviceIoControl.IoControlCode',
        'system_buffer':'AssociatedIrp.SystemBuffer',
        'current_stack_location':'Tail.Overlay.CurrentStackLocation',
        'start':'u.Memory.Start','length':'u.Memory.Length',
        'r#type':'Type',
    }
    native_fields = {
        'length':'Length', 'maximum_length':'MaximumLength', 'buffer':'Buffer',
        'root_directory':'RootDirectory', 'object_name':'ObjectName',
        'attributes':'Attributes', 'security_descriptor':'SecurityDescriptor',
        'security_quality_of_service':'SecurityQualityOfService',
        'status':'Status','information':'Information','allocation_size':'AllocationSize',
        'end_of_file':'EndOfFile','number_of_links':'NumberOfLinks',
        'delete_pending':'DeletePending','directory':'Directory',
        'major_function':'MajorFunction','device_type':'DeviceType',
        'minor_function':'MinorFunction','flags':'Flags','control':'Control',
        'io_status':'IoStatus','share_disposition':'ShareDisposition',
        'version':'Version','revision':'Revision','count':'Count',
        'partial_descriptors':'PartialDescriptors','interface_type':'InterfaceType',
        'bus_number':'BusNumber','partial_resource_list':'PartialResourceList','list':'List',
    }
    for name,(ctype,complete) in types.items():
        declaration = re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct '+name+r'\s*\{(.*?)\n\})',nt,re.S)
        if declaration is None:
            raise SystemExit(f'NT Rust declaration missing: {name}')
        declarations.append(declaration[1])
        for field in re.findall(r'pub\s+(r#\w+|\w+)\s*:',declaration[2]):
            if field.startswith('_') or field=='opaque':
                continue
            mapped = special.get(field,native_fields.get(field))
            if field=='length' and name!='CmPartialResourceDescriptor':
                mapped = 'Length'
            if mapped is None:
                raise SystemExit(f'NT member mapping missing: {name}.{field}')
            comparisons.append((f'{name}.{field}',f'__builtin_offsetof({ctype}, {mapped})'))
            expressions.append(f'core::mem::offset_of!({name}, {field}) as u64')
        if complete:
            for label,operation,expression in [('size','size_of',f'sizeof({ctype})'),('alignment','align_of',f'__alignof({ctype})')]:
                comparisons.append((f'{name}.{label}',expression))
                expressions.append(f'core::mem::{operation}::<{name}>() as u64')
    values = compile_rust_layouts('\n'.join(declarations),expressions)
    return [(name,expr,value) for (name,expr),value in zip(comparisons,values)]


def callback_signatures(rust, native_table, kind='DriverInitializationData'):
    """Compare machine ABI shapes, not pointer pointees or ownership contracts."""
    block = rust.split('pub struct '+kind+' {',1)[1].split('\n}',1)[0]
    members = re.findall(r'\b(Dxgk(?:Ddi|Cb)\w+)\s*;',native_table)
    signatures = []
    for field, arguments, result in re.findall(r'pub (\w+):\s*Option<\s*unsafe extern "system" fn\((.*?)\)\s*(?:->\s*(\w+))?\s*,?\s*>',block,re.S):
        lookup = {'dxgk_ddi_set_vid_pn_source_address_mpo3':'DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3'}.get(field,field)
        native = next((n for n in members if normalize(n)==normalize(lookup)),None)
        if native is None:
            raise SystemExit(f'Native callback missing: {field}')
        params = [p.strip() for p in arguments.split(',') if p.strip()]
        signatures.append((field,native,params,result or 'void'))
    if len(signatures)!=block.count('unsafe extern "system" fn('):
        raise SystemExit('Incomplete Rust callback signature parse')
    return signatures


def native_shape(node):
    kind = node['kind']
    if kind=='PointerType':
        return 'pointer'
    if kind=='BuiltinType':
        name = node['type']['qualType']
        return {'void':'void','long':'i32','int':'i32','unsigned int':'u32',
                'unsigned long':'u32','unsigned char':'u8',
                'unsigned long long':'u64','unsigned __int64':'u64'}[name]
    if kind=='RecordType':
        return 'record:'+normalize(node['decl']['name'])
    if kind=='EnumType':
        return 'u32'
    inner = node.get('inner',[])
    if len(inner)!=1:
        raise SystemExit(f'Unsupported native ABI type: {node}')
    return native_shape(inner[0])


def rust_shape(name):
    if name.startswith('*') or name in ('Pvoid','Handle'):
        return 'pointer'
    if name in ('void','u8','u32','u64','i32'):
        return name
    if name=='NtStatusRaw':
        return 'i32'
    if name=='usize':
        return 'u64'
    if name.startswith('Dxgk'):
        return 'record:'+normalize(name)
    raise SystemExit(f'Unsupported Rust ABI type: {name}')


def signature_results(ast, signatures):
    decoder, records, offset = json.JSONDecoder(), {}, 0
    while offset < len(ast):
        if not ast[offset:].strip():
            break
        start = offset + len(ast[offset:])-len(ast[offset:].lstrip())
        record, offset = decoder.raw_decode(ast,start)
        records[record['name']] = record
    facts = []
    def find_function(node):
        if node['kind']=='FunctionProtoType':
            return node
        for child in node.get('inner',[]):
            found = find_function(child)
            if found is not None:
                return found
        return None
    for field, _, params, result in signatures:
        node = find_function(records['nvwin_signature_'+field])
        if node is None:
            raise SystemExit(f'Native function type missing: {field}')
        actual = [native_shape(n) for n in node['inner']]
        expected = [rust_shape(t) for t in [result]+params]
        facts.append({'field':field,'rust':expected,'wdk':actual})
    return facts


def signature_negative_checks(ast, signatures):
    """Prove the native oracle detects representative real ABI regressions."""
    mutations = [
        ('dxgk_cb_read_device_space',5,'u32',None),
        ('dxgk_ddi_control_interrupt2',1,'*const DxgkArgControlInterrupt2',None),
        ('dxgk_ddi_interrupt_routine',None,None,'u32'),
        ('dxgk_ddi_get_root_page_table_size',None,None,'u32'),
        ('dxgk_ddi_submit_command',None,None,'drop_argument'),
    ]
    for field, index, arg_type, result_type in mutations:
        modified = []
        for name, native, params, result in signatures:
            params = list(params)
            if name==field:
                if index is not None:
                    params[index] = arg_type
                if result_type=='drop_argument':
                    params.pop()
                elif result_type is not None:
                    result = result_type
            modified.append((name,native,params,result))
        mismatches = [f['field'] for f in signature_results(ast,modified) if f['rust']!=f['wdk']]
        if mismatches!=[field]:
            raise SystemExit(f'Native signature negative check failed: {field}: {mismatches}')
    return len(mutations)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--wdk-include', type=Path, required=True)
    parser.add_argument('--sdk-include', type=Path, required=True)
    parser.add_argument('--clang', default='clang')
    args = parser.parse_args()
    wdk, sdk = args.wdk_include.resolve(), args.sdk_include.resolve()
    header = wdk / 'km/dispmprt.h'
    source = header.read_text()
    rust = (ROOT / 'kernel-wddm/src/dxgk.rs').read_text()
    abi = (ROOT / 'src/common/abi/src/wddm.rs').read_text()
    definitions = {
        'DxgkInterface': ('DXGKRNL_INTERFACE', source.split('typedef struct _DXGKRNL_INTERFACE {',1)[1].split('DxgkCbQueryMonitorInterface;',1)[0]+'DxgkCbQueryMonitorInterface;'),
        'DriverInitializationData': ('DRIVER_INITIALIZATION_DATA', source.split('typedef struct _DRIVER_INITIALIZATION_DATA {',1)[1].split('} DRIVER_INITIALIZATION_DATA,',1)[0]),
        'DxgkDeviceInfo': ('DXGK_DEVICE_INFO', source.split('typedef struct _DXGK_DEVICE_INFO {',1)[1].split('} DXGK_DEVICE_INFO,',1)[0]),
    }
    checks = [
        ('DXGK_WHICHSPACE_ROM','DXGK_WHICHSPACE_ROM',0x52696350),
        ('DXGK_WHICHSPACE_CONFIG','DXGK_WHICHSPACE_CONFIG',0),
        ('PCI_COMMON_HEADER.size','sizeof(PCI_COMMON_HEADER)',64),
        ('PCI_MULTIFUNCTION','PCI_MULTIFUNCTION',128),
        ('PCI_DEVICE_TYPE','PCI_DEVICE_TYPE',0),
    ]
    for field, offset in [('VendorID',0),('DeviceID',2),('RevisionID',8),('SubClass',10),
                          ('BaseClass',11),('HeaderType',14),('u.type0.SubVendorID',44),
                          ('u.type0.SubSystemID',46)]:
        checks.append(('PCI_COMMON_HEADER.'+field,'__builtin_offsetof(PCI_COMMON_HEADER, '+field+')',offset))
    assertions = re.findall(r'offset_of!\(\s*(DxgkInterface|DriverInitializationData|DxgkDeviceInfo),\s*(\w+)\s*\)\s*==\s*(0x[\da-fA-F]+|\d+)', rust)
    for kind, field, offset in assertions:
        ctype, body = definitions[kind]
        clean = re.sub(r'//[^\n]*|/\*.*?\*/', '', body, flags=re.S)
        members = re.findall(r'\b(\w+)\s*;', clean)
        lookup = {'dxgk_ddi_set_vid_pn_source_address_mpo3':'DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3'}.get(field,field)
        native = next((n for n in members if normalize(n)==normalize(lookup)),None)
        if native is None:
            raise SystemExit(f'WDK member not found: {kind}.{field}')
        checks.append((f'{kind}.{field}',f'__builtin_offsetof({ctype}, {native})',int(offset,0)))
    if not assertions:
        raise SystemExit('No Rust offset assertions found')
    prefix = re.search(r'size_of::<DxgkInterface>\(\)\s*==\s*(0x[\da-fA-F]+|\d+)',rust)
    if prefix is None:
        raise SystemExit('No interface-prefix size assertion')
    checks.append(('interface_prefix_size','__builtin_offsetof(DXGKRNL_INTERFACE, DxgkCbQueryMonitorInterface)+sizeof(((DXGKRNL_INTERFACE*)0)->DxgkCbQueryMonitorInterface)',int(prefix[1],0)))
    constants = {n:n for n in ('DXGKDDI_INTERFACE_VERSION_WDDM2_0','DXGKDDI_INTERFACE_VERSION_WDDM2_7','DXGKDDI_INTERFACE_VERSION_WDDM3_0','DXGKDDI_INTERFACE_VERSION_WDDM3_1','DXGKDDI_INTERFACE_VERSION_WDDM3_2','DXGK_INTERRUPT_DMA_COMPLETED','DXGK_INTERRUPT_MONITORED_FENCE_SIGNALED')}
    constants.update({'DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_2':'sizeof(DRIVER_INITIALIZATION_DATA)','DXGK_NOTIFY_INTERRUPT_DATA_SIZE':'sizeof(DXGKARGCB_NOTIFY_INTERRUPT_DATA)'})
    for name, expression in constants.items():
        match = re.search(r'pub const '+name+r'\s*:\s*\w+\s*=\s*(0x[\da-fA-F]+|\d+);',abi)
        if match is None:
            raise SystemExit(f'Rust constant missing: {name}')
        checks.append((name,expression,int(match[1],0)))
    checks.extend([
        ('device_info_size','sizeof(DXGK_DEVICE_INFO)',80),
        ('notify_union_start','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, DmaCompleted.SubmissionFenceId)',8),
        ('notify_dma_node','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, DmaCompleted.NodeOrdinal)',12),
        ('notify_dma_engine','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, DmaCompleted.EngineOrdinal)',16),
        ('notify_monitored_node','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, MonitoredFenceSignaled.NodeOrdinal)',8),
        ('notify_monitored_engine','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, MonitoredFenceSignaled.EngineOrdinal)',12),
        ('notify_flags','__builtin_offsetof(DXGKARGCB_NOTIFY_INTERRUPT_DATA, Flags)',72),
    ])
    query_names = {
        'UmDriverPrivate':'DXGKQAITYPE_UMDRIVERPRIVATE', 'DriverCaps':'DXGKQAITYPE_DRIVERCAPS',
        'QuerySegment':'DXGKQAITYPE_QUERYSEGMENT', 'QuerySegment2':'DXGKQAITYPE_QUERYSEGMENT2',
        'QuerySegment3':'DXGKQAITYPE_QUERYSEGMENT3', 'QuerySegment4':'DXGKQAITYPE_QUERYSEGMENT4',
        'GpuMmuCaps':'DXGKQAITYPE_GPUMMUCAPS', 'PageTableLevelDesc':'DXGKQAITYPE_PAGETABLELEVELDESC',
        'PhysicalAdapterCaps':'DXGKQAITYPE_PHYSICALADAPTERCAPS',
        'DriverCapsExt':'DXGKQAITYPE_DISPLAY_DRIVERCAPS_EXTENSION',
    }
    query_enum = abi.split('pub enum QueryAdapterInfoType {',1)[1].split('}',1)[0]
    for name, value in re.findall(r'(\w+)\s*=\s*(\d+)', query_enum):
        checks.append((f'QueryAdapterInfoType.{name}',query_names[name],int(value)))
    mmu_fields = {
        'flags':'Value', 'page_table_update_mode':'PageTableUpdateMode',
        'va_bit_count':'VirtualAddressBitCount',
        'leaf_page_table_size_for_64k_pages':'LeafPageTableSizeFor64KPagesInBytes',
        'page_table_level_count':'PageTableLevelCount', 'legacy_behaviors':'LegacyBehaviors',
    }
    checks.append(('mmu_caps_size','sizeof(DXGK_GPUMMUCAPS)',24))
    for field, value in re.findall(r'offset_of!\(\s*QueryGpuMmuCaps,\s*(\w+)\s*\)\s*==\s*(\d+)',abi):
        checks.append((f'QueryGpuMmuCaps.{field}',f'__builtin_offsetof(DXGK_GPUMMUCAPS, {mmu_fields[field]})',int(value)))
    checks.extend(argument_layouts(rust, source+'\n'+(wdk/'shared/d3dkmddi.h').read_text()))
    nt_source = (ROOT/'kernel-wddm/src/nt.rs').read_text()
    nt_facts = nt_layouts(nt_source)
    checks.extend(nt_facts)
    directory_binding = re.search(r'pub fn IoGetDriverDirectory\((.*?)\)\s*->\s*NtStatusRaw;',nt_source,re.S)
    if directory_binding is None:
        raise SystemExit('IoGetDriverDirectory Rust binding missing')
    parameter_types = [re.sub(r'\s+','',p.split(':',1)[1]) for p in directory_binding[1].split(',') if p.strip()]
    if parameter_types!=['*mutDriverObject','u32','u32','*mutHandle'] or not re.search(r'pub type NtStatusRaw\s*=\s*i32;',nt_source):
        raise SystemExit('IoGetDriverDirectory Rust machine ABI changed; update its native proof')
    directory_value = re.search(r'pub const DRIVER_DIRECTORY_IMAGE:\s*u32\s*=\s*(\d+);',nt_source)
    if directory_value is None:
        raise SystemExit('DRIVER_DIRECTORY_IMAGE constant missing')
    checks.extend([
        ('driver_directory.image','DriverDirectoryImage',int(directory_value[1])),
        ('driver_directory.enum_size','sizeof(DRIVER_DIRECTORY_TYPE)',4),
        ('driver_directory.api_signature','__builtin_types_compatible_p(__typeof__(&IoGetDriverDirectory), NTSTATUS (*)(PDRIVER_OBJECT, DRIVER_DIRECTORY_TYPE, ULONG, PHANDLE))',1),
    ])
    # Unlike ControlInterrupt3, the WDK passes ControlInterrupt2's eight-byte
    # aggregate by value. Check both Rust declaration sites and native signature.
    if not re.search(r'pub dxgk_ddi_control_interrupt2:\s*Option<unsafe extern "system" fn\(Pvoid, DxgkArgControlInterrupt2\)',rust):
        raise SystemExit('ControlInterrupt2 table signature must take the argument by value')
    if not re.search(r'fn dxgk_ddi_control_interrupt2\(\s*miniport_device_context: Pvoid,\s*arg: DxgkArgControlInterrupt2,',rust):
        raise SystemExit('ControlInterrupt2 handler signature must take the argument by value')
    checks.append(('ControlInterrupt2.by_value_signature','__builtin_types_compatible_p(DXGKDDI_CONTROLINTERRUPT2*, NTSTATUS (__stdcall *)(HANDLE, DXGKARG_CONTROLINTERRUPT2))',1))
    code = '#include <ntddk.h>\n#include <dispmprt.h>\nconst unsigned long long nvwin_wdk_values[] = {\n'+',\n'.join(e for _,e,_ in checks)+'\n};\n'
    signatures = callback_signatures(rust, definitions['DriverInitializationData'][1])
    signatures += callback_signatures(rust, definitions['DxgkInterface'][1], 'DxgkInterface')
    code += '\n'.join(f'typedef __typeof__((({"DXGKRNL_INTERFACE" if field.startswith("dxgk_cb_") else "DRIVER_INITIALIZATION_DATA"}*)0)->{native}) nvwin_signature_{field};' for field,native,_,_ in signatures)
    with tempfile.TemporaryDirectory(prefix='nvwin-wdk-native-') as directory:
        temp = Path(directory)
        (temp/'probe.c').write_text(code)
        overlay = {'version':0,'case-sensitive':False,'roots':[{'type':'directory','name':str(p),'contents':contents(p)} for p in (wdk,sdk)]}
        (temp/'overlay.json').write_text(json.dumps(overlay))
        command = [args.clang,'--target=x86_64-pc-windows-msvc','-fms-extensions','-fms-compatibility','-ivfsoverlay',str(temp/'overlay.json'),'-D_AMD64_','-D_KERNEL_MODE','-DDXGKDDI_INTERFACE_VERSION=DXGKDDI_INTERFACE_VERSION_WDDM3_2']
        for p in (wdk/'km',wdk/'shared',wdk/'km/crt',sdk/'shared',sdk/'um',sdk/'ucrt'):
            command += ['-I',str(p)]
        command += ['-S','-emit-llvm',str(temp/'probe.c'),'-o',str(temp/'probe.ll')]
        compiled = subprocess.run(command,text=True,capture_output=True)
        if compiled.returncode:
            raise SystemExit(compiled.stderr)
        llvm = (temp/'probe.ll').read_text()
        array = re.search(r'@nvwin_wdk_values\s*=.*?\[\d+ x i64\]\s*\[(.*?)\]',llvm,re.S)
        if array is None:
            raise SystemExit('Windows-target constants not found in compiler output')
        values = [int(v) for v in re.findall(r'i64 (-?\d+)',array[1])]
        ast_command = command[:-5]+['-Xclang','-ast-dump=json','-Xclang','-ast-dump-filter=nvwin_signature_','-fsyntax-only',str(temp/'probe.c')]
        ast_result = subprocess.run(ast_command,text=True,capture_output=True)
        if ast_result.returncode:
            raise SystemExit(ast_result.stderr)
        signature_facts = signature_results(ast_result.stdout,signatures)
        negative_checks = signature_negative_checks(ast_result.stdout,signatures)
    if len(values)!=len(checks):
        raise SystemExit('Incomplete native compiler result')
    differences = [{'field':name,'rust':expected,'wdk':actual} for (name,_,expected),actual in zip(checks,values) if expected!=actual]
    differences += [f for f in signature_facts if f['rust']!=f['wdk']]
    report = {
        'wdk_header_sha256': hashlib.sha256(header.read_bytes()).hexdigest(),
        'wdk_nt_header_sha256': hashlib.sha256((wdk/'km/wdm.h').read_bytes()).hexdigest(),
        'sdk_versions_header_sha256': hashlib.sha256((sdk/'shared/d3dukmdt.h').read_bytes()).hexdigest(),
        'rust_ddi_source_sha256': hashlib.sha256(rust.encode()).hexdigest(),
        'rust_nt_source_sha256': hashlib.sha256(nt_source.encode()).hexdigest(),
        'target': 'x86_64-pc-windows-msvc',
        'checked_fields': len(checks),
        'checked_nt_fields': len(nt_facts),
        'checked_callback_signatures': len(signature_facts),
        'signature_negative_checks': negative_checks,
        'header_warnings': compiled.stderr.count('warning:'),
        'differences': differences,
        'passed': not differences,
        'scope': 'complete WDK/SDK headers; selected ABI facts and callback machine ABI shapes, no pointer-pointee/ownership/IRQL or Windows execution proof',
        'facts': [{'field':name,'rust':expected,'wdk':actual} for (name,_,expected),actual in zip(checks,values)],
        'callback_signatures': signature_facts,
    }
    print(json.dumps(report,indent=2))
    return int(bool(differences))

if __name__=='__main__':
    raise SystemExit(main())
