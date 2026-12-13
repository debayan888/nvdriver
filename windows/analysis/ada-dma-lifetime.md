# Device-visible Ada allocation lifetime

The [Microsoft FreeAdl contract](https://learn.microsoft.com/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_freeadl)
prohibits further GPU access after release and specifies PASSIVE_LEVEL.
The ADL may describe IOMMU logical addresses. CPU physical addresses cannot
substitute for them. The Windows 10.0.26100.0 d3dkmddi.h declarations for
BeginExclusiveAccess and EndExclusiveAccess also require PASSIVE_LEVEL.
Their declarations alone cannot establish that engines have stopped.

Ordinary CPU preparation uses automatic cleanup. Before any future operation
can expose addresses to a device, the adapter must move the prepared memory
into AdaDmaBacking and store that object in persistent adapter state. The
wrapper keeps the original owner in ManuallyDrop. A borrowed role lease
requires exclusive Rust access. A timeout or error return does not reclaim
the allocations. The only conversion back to ordinary cleanup is unsafe and
consumes the wrapper. It requires independent proof of stopped access, cache
synchronization, blocked new submissions and live adapter callbacks.

Losing the wrapper leaks all associated allocations. Never use a transient
stack variable as the only owner across a hardware submission. Native startup
does not yet use this API. Integration still needs persistent storage,
stop/remove/reset coordination, cache publication and hardware-specific
drain evidence. No flag or callback result in this change certifies those facts.

The host fixture simulates failed submission after acquiring a real lease.
All nine mock objects and both pool allocations survive the failure and are
released once after simulated teardown. The fixture never exposes addresses
to hardware. New compiler checks reject reclaim while a lease remains live
and reclaim without an unsafe boundary. Four earlier lifetime checks remain.
The 24-export compile-only PE retains the owner transitions and dispatches the
three roles with the retained owner. It passed inspection at 27,648 bytes with
a maximum detected frame of 616 bytes. See [reports](../reports/ada-v0.17.1/).
