# FWSEC preparation on RTX 4050 Laptop • v0.23

## Scope

T06–T08 remain open. This checkpoint prepares the firmware bytes and their
addresses for a normal boot. It never starts a processor. The production board
list is empty. No OEM package, signature authenticity, laptop fuse reading or
live Windows device has been validated.

## Ownership and limits

1. The firmware reader remembers the adapter handle used during selection.
   Its boot plan borrows the five parsed files and matching ROM. Two compile
   probes check that borrowed plans cannot escape the ROM lifetime. The
   crate-internal constructor assumes the caller has established provenance.
2. Reject a null or mismatched callback handle, a FWSEC engine mask other than
   GSP alone (0x400), or unsupported signature selection before allocation.
   The fuse value is supplied by the caller. Handle equality cannot detect
   reuse after removal or restart. A generation guard is still required.
3. Reserve a tenth WDDM buffer in the same budget and address checks as the
   other nine. Derive the FRTS command from the handoff's reserved region.
   The V3 writer requires a unique DMEM mapper and checks that the interface
   table, mapper, command including padding and signature are pairwise disjoint
   in the original data. Reject aliases before copying. The generic Linux
   comparison path retains its original mapper selection semantics.
4. Lease the prepared FWSEC descriptor for GSP. Scrubber, Booter load and
   Booter unload remain SEC2 roles. Retain all ten objects across simulated
   submission errors. Losing the retained owner leaks the objects. Release
   after submission still requires independent evidence of DMA quiescence.

## Reference and evidence

The public NVIDIA 620.85.02 source at f6913565e860631c94879f463d0f3e0a7e7da9e2
provides command preparation in kern_vbios_tu102.c (s_vbiosPatchInterfaceData
and kvbiosPrepareFwsecCmd_TU102) and the FRTS check in
kernel_gsp_falcon_ga102.c. The extra layout and engine restrictions are local
policy. Compatibility with real laptop ROMs remains unknown.

[Offline reports](../reports/ada-v0.23/) cover 142 workspace tests and the
selected boundary checks. Nine preparation tests include all 30 simulated
object creation, mapping and ADL failures, two private allocation failures,
a tenth-buffer address collision and late command failure. The 14 FWSEC
tests include adjacent valid ranges and malformed overlaps. The retained
x64 probe reports a 920-byte largest stack frame. This measures individual
compiled frames, not cumulative kernel stack use.

Next trace GSP reset, FWSEC staging, completion and error exits against the
surrounding public call graph. Use simulated I/O first. Keep native startup
disabled pending trusted inputs, adapter lifetime management, memory visibility,
quiescence and isolated Windows recovery testing.
