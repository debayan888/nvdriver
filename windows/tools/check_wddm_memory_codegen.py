#!/usr/bin/env python3
"""Retain all WDDM memory methods in a compile-only Windows native PE and audit it.

The synthetic PE is never executed or staged as a driver. Its exports exist only
to retain methods that the unfinished miniport does not yet call, allowing stack,
instruction and import checks before future native integration.
"""
from __future__ import annotations
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[1]


def main()->int:
    nt=(ROOT/'kernel-wddm/src/nt.rs').read_text()
    aliases='use core::ffi::c_void;\n'+'\n'.join(re.search(r'pub type '+name+r'\b.*?;',nt)[0] for name in ('Handle','Pvoid','NtStatusRaw'))
    aliases+='\n'+'\n'.join(re.search(r'pub const '+name+r'\b.*?;',nt)[0] for name in ('POOL_FLAG_NON_PAGED','NVWIN_POOL_TAG'))
    aliases+='\n#[link(name="ntoskrnl")] unsafe extern "system" {\n'+'\n'.join(re.search(r'pub fn '+name+r'\b.*?;',nt)[0] for name in ('ExAllocatePool2','ExFreePoolWithTag','MmMapIoSpaceEx','MmUnmapIoSpace'))+'\n}'
    for name in ('CmPartialResourceDescriptor','CmPartialResourceList','CmFullResourceDescriptor','CmResourceList'):
        aliases+='\n'+re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct '+name+r'\s*\{.*?\n\})',nt,re.S)[1]
    for name in ('CM_RESOURCE_TYPE_MEMORY','CM_RESOURCE_TYPE_MEMORY_LARGE','PAGE_NOCACHE','PAGE_READWRITE'):
        aliases+='\n'+re.search(r'pub const '+name+r'\b.*?;',nt,re.S)[0]
    aliases+='\n#[link(name="hal")] unsafe extern "system" {\n'+'\n'.join(re.search(r'pub fn '+name+r'\b.*?;',nt,re.S)[0] for name in ('KeQueryPerformanceCounter','KeStallExecutionProcessor'))+'\n}'
    code='#![no_std]\nmod nt{'+aliases+'}\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/wddm_memory.rs"))}] mod memory;\n'
    code+='use memory as wddm_memory;\n'+f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/wddm_interface.rs"))}] mod interface;\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/intrinsics.rs"))}] mod intrinsics;\n'
    code+='use interface as wddm_interface;\n'+f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/ada_preparation.rs"))}] mod preparation;\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/laptop_boot.rs"))}] mod laptop_boot;\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/pci.rs"))}] mod pci;\n'
    code+=f'#[path={json.dumps(str(ROOT/"kernel-wddm/src/falcon_io.rs"))}] mod native_io;\n'
    code+=r'''
use memory::{MemoryCallbacks,WddmMemory,CachePolicy,AllocationKind};
use interface::BoundMemoryCallbacks;
use nv_win_core::gpu::gsp_boot::PageRun;
use laptop_boot::LaptopBootPlan;
use nv_win_core::gpu::ada_wpr::FramebufferInputs;
use preparation::{AdaPreparedMemory,PreparedBuffer,PreparedHs};
use nv_win_core::gpu::falcon_hs::{HsLaunchPlan,HsLimits,MailboxInputs,MailboxReadback};
use nv_win_core::gpu::{falcon_dma::{HsDmaPlan,FalconDmaIo},fwsec::HsUcode, falcon_reset::{AdaFalcon,FalconResetIo,ResetBudget,reset}};
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinFrtsCompletionProbe(owner:*const AdaPreparedMemory,read:unsafe extern "system" fn(u32,*mut u32)->u32)->u32 {
    if owner.is_null(){return 0;}
    let Ok(region)=unsafe{&*owner}.frts_region() else{return 0;};
    u32::from(region.check_completion(|address|{
        let mut value=0;
        let status=unsafe{read(address,&mut value)};
        if status==0{Ok(value)}else{Err(nv_win_abi::NvStatus(status))}
    }).is_ok())
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinFrtsProbe(owner:*const AdaPreparedMemory,rom:*const u8,len:usize,fuse:u32,out:*mut u8,capacity:usize)->usize {
    if owner.is_null() || rom.is_null() || out.is_null() || len>isize::MAX as usize || capacity>isize::MAX as usize {return 0;}
    let Ok(region)=unsafe{&*owner}.frts_region() else{return 0;};
    let Ok(plan)=region.plan(unsafe{core::slice::from_raw_parts(rom,len)},fuse) else{return 0;};
    plan.write_image(unsafe{core::slice::from_raw_parts_mut(out,capacity)}).map_or(0,|p|p.used_bytes as usize)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinReleaseProbe(data:*const u8,size:usize,release:*const u8,length:usize)->usize {
    use nv_win_core::gpu::{chip_arch::ArchFamily,gsp_image::GspElfImage};
    if data.is_null() || release.is_null() || size>isize::MAX as usize || length>isize::MAX as usize {return 0;}
    let elf=unsafe{core::slice::from_raw_parts(data,size)};
    let expected=unsafe{core::slice::from_raw_parts(release,length)};
    let Ok(version)=core::str::from_utf8(expected) else{return 0;};
    GspElfImage::parse_for_release(elf,ArchFamily::Ada,false,version).map_or(0,|image|image.fw_image.len()^image.signature.len())
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaPrepareProbe(binding:*const BoundMemoryCallbacks,plan:*const LaptopBootPlan<'_>,platform:*const preparation::BootInputs,out:*mut AdaPreparedMemory,physical:u64,device:u64,budget:usize)->i32 {
    if binding.is_null() || plan.is_null() || platform.is_null() || out.is_null(){return -1;}
    match unsafe{AdaPreparedMemory::prepare(&*binding,&*plan,*platform,physical,device,budget)} {
        Ok(owner)=>{unsafe{core::ptr::write(out,owner)};0},Err(status)=>status.raw()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaAccessProbe(owner:*const AdaPreparedMemory,role:usize)->u64 {
    if owner.is_null(){return 0;}
    let role=match role {0=>PreparedBuffer::Metadata,1=>PreparedBuffer::PageTables,2=>PreparedBuffer::Firmware,3=>PreparedBuffer::Bootloader,4=>PreparedBuffer::Signature,5=>PreparedBuffer::CrashReport,6=>PreparedBuffer::BooterLoad,7=>PreparedBuffer::BooterUnload,8=>PreparedBuffer::Scrubber,9=>PreparedBuffer::FwsecFrts,_=>return 0};
    let owner=unsafe{&*owner};let bytes=unsafe{owner.bytes(role)};
    owner.normal_boot_argument() ^ bytes.len() as u64 ^ u64::from(bytes.first().copied().unwrap_or(0))
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaCloseProbe(owner:*mut AdaPreparedMemory){if !owner.is_null(){unsafe{(*owner).close()};}}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaDropProbe(owner:*mut AdaPreparedMemory){if !owner.is_null(){unsafe{core::ptr::drop_in_place(owner)};}}

struct FalconProbeIo {
    read:unsafe extern "system" fn(u32,*mut u32)->u32,
    write:unsafe extern "system" fn(u32,u32)->u32,
}
impl FalconDmaIo for FalconProbeIo {
    fn read32(&mut self,register:u32)->Result<u32,nv_win_abi::NvStatus>{
        let mut value=0;let status=unsafe{(self.read)(register,&mut value)};
        if status==0{Ok(value)}else{Err(nv_win_abi::NvStatus(status))}
    }
    fn write32(&mut self,register:u32,value:u32)->Result<(),nv_win_abi::NvStatus>{
        let status=unsafe{(self.write)(register,value)};
        if status==0{Ok(())}else{Err(nv_win_abi::NvStatus(status))}
    }
}
struct ResetProbeIo {
    access_flags:u32,
    dma:FalconProbeIo,
    clock:unsafe extern "system" fn(*mut u64)->u32,
    step:unsafe extern "system" fn()->u32,
}
impl FalconDmaIo for ResetProbeIo {
    fn read32(&mut self,r:u32)->Result<u32,nv_win_abi::NvStatus>{self.dma.read32(r)}
    fn write32(&mut self,r:u32,v:u32)->Result<(),nv_win_abi::NvStatus>{self.dma.write32(r,v)}
}
impl FalconResetIo for ResetProbeIo {
    fn now_us(&mut self)->Result<u64,nv_win_abi::NvStatus>{let mut v=0;let st=unsafe{(self.clock)(&mut v)};if st==0{Ok(v)}else{Err(nv_win_abi::NvStatus(st))}}
    fn poll_step(&mut self)->Result<(),nv_win_abi::NvStatus>{let st=unsafe{(self.step)()};if st==0{Ok(())}else{Err(nv_win_abi::NvStatus(st))}}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinFalconResetProbe(
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    clock:unsafe extern "system" fn(*mut u64)->u32,step:unsafe extern "system" fn()->u32,
    engine:u32,chip:u32,timeout:u64,reads:u32,diagnostic:*mut u32)->u32 {
    let engine=match engine{0=>AdaFalcon::Gsp,1=>AdaFalcon::Sec2,_=>return 0x1f};
    let budget=match ResetBudget::new(timeout,reads){Ok(b)=>b,Err(e)=>return e.0};
    match reset(&mut ResetProbeIo{access_flags:0,dma:FalconProbeIo{read,write},clock,step},engine,chip,budget) {
        Ok(report)=>{if !diagnostic.is_null(){unsafe{diagnostic.write(u32::from(report.pre_reset_ready)|((report.core_selection as u32)<<8))};}0},
        Err(error)=>{if !diagnostic.is_null(){unsafe{diagnostic.write(error.phase as u32)};}error.status.0}
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinFalconTransferProbe(plan:*const HsDmaPlan,which:u32,
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    base:u32,polls:u32)->u32 {
    if plan.is_null() || which>1{return 0x1f;}
    let p=unsafe{&*plan};let transfer=if which==0{p.imem()}else{p.dmem()};
    transfer.execute(&mut FalconProbeIo{read,write},base,polls).err().map_or(0,|e|e.0)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinFalconPlanProbe(u:*const HsUcode,dma:u64,bytes:usize,out:*mut HsDmaPlan)->u32{
    if u.is_null() || out.is_null(){return 0x1f;}
    match HsDmaPlan::new(unsafe{&*u},dma,bytes){Ok(p)=>{unsafe{out.write(p)};0},Err(e)=>e.0}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaHsPlanProbe(owner:*const AdaPreparedMemory,role:usize,out:*mut HsDmaPlan)->i32{
    if owner.is_null() || out.is_null(){return -1;}
    let role=match role{0=>PreparedHs::BooterLoad,1=>PreparedHs::BooterUnload,2=>PreparedHs::Scrubber,3=>PreparedHs::FwsecFrts,_=>return -1};
    match unsafe{&*owner}.hs_dma_plan(role){Ok(p)=>{unsafe{out.write(p)};0},Err(e)=>e.raw()}
}
fn mailbox_digest(m:MailboxReadback)->u64 {
    let value=|v:Option<Result<u32,nv_win_abi::NvStatus>>|->u64{match v{None=>0,Some(Ok(n))=>u64::from(n)|1<<32,Some(Err(e))=>u64::from(e.0)|2<<32}};
    value(m.first).rotate_left(7)^value(m.second)
}
fn run_hs(plan:&HsLaunchPlan,io:&mut ResetProbeIo,flags:u32,first:u32,second:u32,limits:HsLimits,out:*mut u64)->u32 {
    let inputs=MailboxInputs{first:if flags&1!=0{Some(first)}else{None},second:if flags&2!=0{Some(second)}else{None}};
    match plan.stage(io,inputs,limits).and_then(|token|token.start_and_wait()) {
        Ok(report)=>{if !out.is_null(){unsafe{out.write(mailbox_digest(report.mailboxes))};}0},
        Err(error)=>{if !out.is_null(){unsafe{out.write(mailbox_digest(error.mailboxes)^(u64::from(error.phase as u32)<<48))};}error.status.0}
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinHsPlanProbe(engine:u32,u:*const HsUcode,dma:u64,bytes:usize,out:*mut HsLaunchPlan)->u32 {
    if u.is_null()||out.is_null(){return 0x1f;}
    let engine=match engine{0=>AdaFalcon::Gsp,1=>AdaFalcon::Sec2,_=>return 0x1f};
    match HsLaunchPlan::new(engine,unsafe{&*u},dma,bytes){Ok(p)=>{unsafe{out.write(p)};0},Err(e)=>e.0}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinHsSequenceProbe(plan:*const HsLaunchPlan,
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    clock:unsafe extern "system" fn(*mut u64)->u32,step:unsafe extern "system" fn()->u32,
    flags:u32,first:u32,second:u32,dma_reads:u32,halt_us:u64,halt_reads:u32,out:*mut u64)->u32 {
    if plan.is_null(){return 0x1f;}
    let limits=match HsLimits::new(dma_reads,halt_us,halt_reads){Ok(v)=>v,Err(e)=>return e.0};
    run_hs(unsafe{&*plan},&mut ResetProbeIo{access_flags:0,dma:FalconProbeIo{read,write},clock,step},flags,first,second,limits,out)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaHsLeaseSequenceProbe(owner:*const AdaPreparedMemory,role:u32,
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    clock:unsafe extern "system" fn(*mut u64)->u32,step:unsafe extern "system" fn()->u32,
    flags:u32,first:u32,second:u32,dma_reads:u32,halt_us:u64,halt_reads:u32,out:*mut u64)->u32 {
    if owner.is_null(){return 0x1f;}
    let role=match role{0=>PreparedHs::BooterLoad,1=>PreparedHs::BooterUnload,2=>PreparedHs::Scrubber,3=>PreparedHs::FwsecFrts,_=>return 0x1f};
    let limits=match HsLimits::new(dma_reads,halt_us,halt_reads){Ok(v)=>v,Err(e)=>return e.0};
    let lease=match unsafe{&*owner}.hs_launch_lease(role){Ok(v)=>v,Err(e)=>return e.raw() as u32};
    run_hs(lease.plan(),&mut ResetProbeIo{access_flags:0,dma:FalconProbeIo{read,write},clock,step},flags,first,second,limits,out)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinRetainProbe(owner:*mut AdaPreparedMemory,out:*mut preparation::AdaDmaBacking)->i32 {
    if owner.is_null() || out.is_null(){return -1;}
    match preparation::AdaDmaBacking::retain(unsafe{owner.read()}) {
        Ok(b)=>{unsafe{out.write(b)};0},Err(e)=>e.raw()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinQuiescentProbe(owner:*mut preparation::AdaDmaBacking){
    if !owner.is_null(){drop(unsafe{owner.read().into_quiescent()});}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinQueueProbe(libos:*const nv_win_core::gpu::ada_libos::AdaLibos,runs:*const PageRun,count:usize,args:*const nv_win_core::gpu::ada_queue::NormalArgs,shared:*mut u8,page:*mut u8)->u32 {
    use nv_win_core::gpu::ada_queue::{QueuePlan,SHARED_BYTES,PAGE_COUNT};
    if libos.is_null() || runs.is_null() || args.is_null() || shared.is_null() || page.is_null() || count>PAGE_COUNT {return 1;}
    let Ok(plan)=QueuePlan::new(unsafe{&*libos},unsafe{core::slice::from_raw_parts(runs,count)}) else{return 2};
    let out=unsafe{core::slice::from_raw_parts_mut(shared,SHARED_BYTES)};
    let rm=unsafe{core::slice::from_raw_parts_mut(page,4096)};
    if plan.prepare(out,rm,unsafe{*args}).is_ok(){0}else{3}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinLibosProbe(runs:*const [PageRun;11],flags:u32,out:*mut u8,len:usize,index:usize)->u64 {
    use nv_win_core::gpu::ada_libos::AdaLibos;
    if runs.is_null() || out.is_null() || len>0x100000 {return 0;}
    let r=unsafe{&*runs};
    let logs=[r[1],r[2],r[3],r[4],r[5],r[6],r[7],r[8]];
    let Ok(plan)=AdaLibos::new(r[0],logs,r[9],(flags&1!=0).then_some(r[10])) else{return 0};
    let bytes=unsafe{core::slice::from_raw_parts_mut(out,len)};
    let result=if flags&4!=0 {plan.prepare_log(index,bytes)}else{plan.write_table(flags&2!=0,bytes)};
    if result.is_err(){0}else{plan.table_address()}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinPrefixProbe(owner:*mut preparation::AdaDmaBacking,
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    clock:unsafe extern "system" fn(*mut u64)->u32,step:unsafe extern "system" fn()->u32,
    chip:u32,access_flags:u32,timeout:u64,reads:u32)->u32 {
    if owner.is_null(){return 0x1f;}
    let budget=match ResetBudget::new(timeout,reads){Ok(v)=>v,Err(e)=>return e.0};
    let limits=match HsLimits::new(reads,timeout,reads){Ok(v)=>v,Err(e)=>return e.0};
    let mut transport=ResetProbeIo{access_flags,dma:FalconProbeIo{read,write},clock,step};
    match unsafe{&mut *owner}.simulate_normal_prefix(&mut transport,chip,budget,limits){
        Ok(_)=>0,Err(_)=>1
    }
}
impl preparation::BootSimulation for ResetProbeIo {
    fn access(&mut self)->Result<preparation::BootAccess,nv_win_abi::NvStatus>{
        let flags=self.access_flags;
        Ok(preparation::BootAccess{virtualized:flags&1!=0,gsp_client:flags&2!=0,full_chip_reset:flags&4!=0})
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinAdaRoleProbe(owner:*mut preparation::AdaDmaBacking,role:u32,
    read:unsafe extern "system" fn(u32,*mut u32)->u32,write:unsafe extern "system" fn(u32,u32)->u32,
    clock:unsafe extern "system" fn(*mut u64)->u32,step:unsafe extern "system" fn()->u32,
    chip:u32,flags:u32,address:u64,timeout:u64,reads:u32,out:*mut u64)->u32 {
    use nv_win_core::gpu::ada_hs_role::*;
    if owner.is_null(){return 0x1f;}
    let owner=unsafe{&mut *owner};let normal=owner.normal_boot_argument();
    let role=match role{0=>PreparedHs::BooterLoad,1=>PreparedHs::BooterUnload,2=>PreparedHs::Scrubber,_=>return 0x1f};
    let lease=match owner.lease(role){Ok(v)=>v,Err(e)=>return e.raw() as u32};
    let budget=match ResetBudget::new(timeout,reads){Ok(v)=>v,Err(e)=>return e.0};
    let limits=match HsLimits::new(reads,timeout,reads){Ok(v)=>v,Err(e)=>return e.0};
    let mut transport=ResetProbeIo{access_flags:0,dma:FalconProbeIo{read,write},clock,step};
    let mut io=CoreRoleIo::new(&mut transport,chip,budget,limits);
    let plan=Some(lease.plan());
    let result=match role{
        PreparedHs::BooterLoad=>booter_load(&mut io,plan,normal),
        PreparedHs::BooterUnload=>booter_unload_if_needed(&mut io,plan,address,UnloadState{entering_gc6:flags&1!=0,full_chip_reset:flags&2!=0}),
        PreparedHs::Scrubber=>scrubber_if_needed(&mut io,plan),
        PreparedHs::FwsecFrts=>return 0x1f,
    };
    let (status,diag)=match result{
        Ok(RoleOutcome::Skipped)=>(0,1),
        Ok(RoleOutcome::Executed{before,after})=>(0,mailbox_digest(before)^mailbox_digest(after).rotate_left(13)),
        Err(e)=>(e.status.0,mailbox_digest(e.mailboxes)^(u64::from(e.phase as u32)<<48))
    };
    if !out.is_null(){unsafe{out.write(diag)};}
    status
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinNativeFalconAttachProbe(mapping:*mut pci::MappedBar0,cancelled:*const core::sync::atomic::AtomicBool,engine:u32,timeout:u64,operations:u32,out:*mut native_io::NativeFalconIo<'static>)->u32{
    if mapping.is_null() || cancelled.is_null() || out.is_null(){return 0x1f;}
    let engine=match engine{0=>AdaFalcon::Gsp,1=>AdaFalcon::Sec2,_=>return 0x1f};
    match unsafe{native_io::NativeFalconIo::attach(&mut *mapping,&*cancelled,engine,timeout,operations)} {
        Ok(owner)=>{unsafe{out.write(owner)};0},Err(e)=>e.0
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinNativeFalconOperationProbe(owner:*mut native_io::NativeFalconIo<'static>,operation:u32,register:u32,value:u32,out:*mut u64)->u32{
    if owner.is_null(){return 0x1f;}
    let owner=unsafe{&mut *owner};
    let result=match operation{0=>owner.read32(register).map(u64::from),1=>owner.write32(register,value).map(|_|0),2=>owner.now_us(),3=>owner.poll_step().map(|_|0),_=>return 0x1f};
    match result{Ok(value)=>{if !out.is_null(){unsafe{out.write(value)};}0},Err(e)=>e.0}
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>)->! {loop{core::hint::spin_loop();}}
#[unsafe(no_mangle)]
pub extern "system" fn CodegenProbe()->i32 {0}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryCaptureProbe(original:*const u8,available:usize,out:*mut BoundMemoryCallbacks)->i32 {
    if out.is_null(){return -1;}
    match unsafe{BoundMemoryCallbacks::capture(original,available)} {
        Ok(binding)=>{unsafe{core::ptr::write(out,binding)};0},Err(status)=>status.raw()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinBoundAllocateProbe(binding:*const BoundMemoryCallbacks,out:*mut WddmMemory,bytes:usize,physical:u64,device:u64)->i32 {
    if binding.is_null() || out.is_null(){return -1;}
    let binding=unsafe{&*binding};
    match unsafe{WddmMemory::allocate(binding.callbacks(),binding.adapter_handle(),bytes,physical,device,CachePolicy::Cached,AllocationKind::Pages)} {
        Ok(owner)=>{unsafe{core::ptr::write(out,owner)};0},Err(status)=>status.raw()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryAllocateProbe(
    api:*const MemoryCallbacks,adapter:nt::Handle,out:*mut WddmMemory,
    bytes:usize,physical:u64,device:u64,cache:u32,kind:u32)->i32 {
    if api.is_null() || out.is_null(){return -1;}
    let cache=match cache {0=>CachePolicy::NonCached,1=>CachePolicy::Cached,2=>CachePolicy::WriteCombined,_=>return -1};
    let kind=match kind {0=>AllocationKind::Pages,1=>AllocationKind::Contiguous,_=>return -1};
    match unsafe {WddmMemory::allocate(&*api,adapter,bytes,physical,device,cache,kind)} {
        Ok(owner)=>{unsafe{core::ptr::write(out,owner)};0},Err(status)=>status.raw()
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryRunsProbe(owner:*const WddmMemory,out:*mut PageRun,count:usize)->usize {
    if owner.is_null() || (out.is_null() && count!=0){return usize::MAX;}
    let output=if count==0 {&mut []}else{unsafe{core::slice::from_raw_parts_mut(out,count)}};
    unsafe{&*owner}.page_runs(output).unwrap_or(usize::MAX)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryAccessProbe(owner:*mut WddmMemory,value:u8)->usize {
    if owner.is_null(){return usize::MAX;}
    let owner=unsafe{&mut *owner};
    let empty=owner.is_empty();let length=owner.len();let capacity=owner.capacity();
    let bytes=unsafe{owner.storage_mut()};
    if let Some(first)=bytes.first_mut(){*first=value;}
    let first=unsafe{owner.storage()}.first().copied().unwrap_or(0);
    length^capacity^usize::from(first)^usize::from(empty)
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryCloseProbe(owner:*mut WddmMemory) {
    if !owner.is_null(){unsafe{(*owner).close()};}
}
#[unsafe(no_mangle)]
pub unsafe extern "system" fn NvwinMemoryDropProbe(owner:*mut WddmMemory) {
    if !owner.is_null(){unsafe{core::ptr::drop_in_place(owner)};}
}
'''
    settings=os.environ.copy();settings['RUSTUP_TOOLCHAIN']='1.100.1'
    settings['CARGO_TARGET_DIR']=str(ROOT/'target/wddm-memory-codegen')
    settings.pop('CARGO_ENCODED_RUSTFLAGS',None)
    sysroot=Path(subprocess.check_output(['rustc','--print','sysroot'],cwd=ROOT,env=settings,text=True).strip())
    compiler=subprocess.check_output(['rustc','-vV'],cwd=ROOT,env=settings,text=True)
    host=next(line[6:] for line in compiler.splitlines() if line.startswith('host: '))
    linker=sysroot/'lib/rustlib'/host/'bin/rust-lld'
    settings['RUSTFLAGS']=f'-C linker={linker} -C target-feature=-avx,-avx2,-fma -C link-arg=/DEBUG:NONE'
    flags=['/NODEFAULTLIB','/SUBSYSTEM:NATIVE','/DRIVER','/ENTRY:CodegenProbe','/INTEGRITYCHECK','/DYNAMICBASE','/HIGHENTROPYVA','/NXCOMPAT','/OPT:REF','/OPT:ICF']
    if 'WDK_KM_LIB_DIR' not in os.environ:
        raise SystemExit('Set WDK_KM_LIB_DIR to the external x64 WDK kernel import-library directory')
    wdk=Path(os.environ['WDK_KM_LIB_DIR'])
    library_hash=hashlib.sha256((wdk/'ntoskrnl.lib').read_bytes()).hexdigest()
    settings['RUSTFLAGS']+=' -L native='+str(wdk)
    settings['RUSTFLAGS']+=''.join(' -C link-arg='+flag for flag in flags)
    with tempfile.TemporaryDirectory(prefix='nvwin-memory-codegen-') as directory:
        temp=Path(directory);(temp/'src').mkdir()
        manifest='[package]\nname="nvwin-wddm-memory-probe"\nversion="0.0.0"\nedition="2024"\n[lib]\ncrate-type=["cdylib"]\n[dependencies]\n'
        manifest+=f'nv-win-core={{path={json.dumps(str(ROOT/"src/nvidia"))}}}\n'
        manifest+=f'nv-win-abi={{path={json.dumps(str(ROOT/"src/common/abi"))}}}\n'
        manifest+='[profile.release]\npanic="abort"\ncodegen-units=1\nopt-level=2\nlto=true\n'
        (temp/'Cargo.toml').write_text(manifest);(temp/'src/lib.rs').write_text(code)
        built=subprocess.run(['cargo','build','--offline','--release','--target','x86_64-pc-windows-msvc','--manifest-path',str(temp/'Cargo.toml')],cwd=ROOT,env=settings,capture_output=True,text=True)
        if built.returncode: raise SystemExit(built.stdout+built.stderr)
        binary=ROOT/'target/wddm-memory-codegen/x86_64-pc-windows-msvc/release/nvwin_wddm_memory_probe.dll'
        try:
            checked=subprocess.run(['python3',str(ROOT/'tools/check_kernel_module.py'),str(binary)],cwd=ROOT,capture_output=True,text=True)
            audit=json.loads(checked.stdout)
            audit['sha256']=hashlib.sha256(binary.read_bytes()).hexdigest()
            export_dump=subprocess.check_output(['llvm-objdump','-p',str(binary)],text=True)
            exports=['NvwinQueueProbe','NvwinLibosProbe','NvwinPrefixProbe','NvwinFrtsCompletionProbe','NvwinFrtsProbe','NvwinReleaseProbe','NvwinRetainProbe','NvwinQuiescentProbe','NvwinAdaRoleProbe','NvwinHsPlanProbe','NvwinHsSequenceProbe','NvwinAdaHsLeaseSequenceProbe','NvwinNativeFalconAttachProbe','NvwinNativeFalconOperationProbe','NvwinFalconResetProbe','NvwinFalconTransferProbe','NvwinFalconPlanProbe','NvwinAdaHsPlanProbe','NvwinAdaPrepareProbe','NvwinAdaAccessProbe','NvwinAdaCloseProbe','NvwinAdaDropProbe','CodegenProbe','NvwinMemoryCaptureProbe','NvwinBoundAllocateProbe','NvwinMemoryAllocateProbe','NvwinMemoryRunsProbe','NvwinMemoryAccessProbe','NvwinMemoryCloseProbe','NvwinMemoryDropProbe']
            if not all(name in export_dump for name in exports): raise SystemExit('Compile-only memory probe lost a method-retaining export')
        finally:
            binary.unlink(missing_ok=True)
        audit['path']='compile-only memory component probe; binary deleted'
    report={'passed':audit.get('passed') is True,'scope':'WDDM memory/interface, Ada queue backing, RMARGS, LibOS table and log preparation and simulated normal boot through FRTS, Falcon DMA/reset/HS roles and staging-start-halt and restricted native I/O methods retained through synthetic exported shims; compile/disassembly only; no PE execution or driver installation',
        'retained_exports':exports,'ntoskrnl_import_library_sha256':library_hash,'audit':audit,'source_sha256':{name:hashlib.sha256((ROOT/name).read_bytes()).hexdigest() for name in
        ('kernel-wddm/src/laptop_boot.rs','kernel-wddm/src/falcon_io.rs','kernel-wddm/src/pci.rs','kernel-wddm/src/ada_preparation.rs','src/nvidia/src/gpu/ada_artifacts.rs','src/nvidia/src/gpu/ada_wpr.rs','src/nvidia/src/gpu/gsp_payload.rs','src/nvidia/src/gpu/boot_artifacts.rs','src/nvidia/src/gpu/fwsec.rs','src/nvidia/src/gpu/falcon_dma.rs','src/nvidia/src/gpu/ada_hs_role.rs','src/nvidia/src/gpu/falcon_hs.rs','src/nvidia/src/gpu/falcon_reset.rs','src/nvidia/src/gpu/gsp_boot.rs','src/nvidia/src/gpu/gsp_image.rs','src/nvidia/src/gpu/ada_queue.rs','src/nvidia/src/gpu/ada_libos.rs','src/nvidia/src/gpu/ga10x_gsp.rs','kernel-wddm/src/wddm_memory.rs','kernel-wddm/src/wddm_interface.rs','kernel-wddm/src/intrinsics.rs','kernel-wddm/src/nt.rs','src/common/abi/src/wddm.rs','tools/check_kernel_module.py','tools/check_wddm_memory_codegen.py')}}
    print(json.dumps(report,indent=2));return int(not report['passed'])


if __name__=='__main__': raise SystemExit(main())
