//! Host-only admission/lifecycle checks; these do not execute GPU firmware.
use nv_win_abi::wddm::PciResourceBar;
use nv_win_abi::NvStatus;
use nv_win_core::gpu::chip_arch::{ArchFamily, NV_PMC_BOOT_0, NV_PMC_BOOT_42};
use nv_win_core::gpu::{AdapterLifecycle, GpuAdapter, MmioAccess, NV_PCFG_VENDOR_DEVICE};

struct LaptopMmio(u16);

impl MmioAccess for LaptopMmio {
    fn read32(&self, offset: u32) -> u32 {
        match offset {
            NV_PMC_BOOT_0 => 0,
            // Synthetic Ada architecture input. No physical AD107 register capture is claimed.
            NV_PMC_BOOT_42 => 0x190 << 20,
            NV_PCFG_VENDOR_DEVICE => (u32::from(self.0) << 16) | 0x10de,
            _ => 0,
        }
    }

    fn write32(&mut self, _: u32, _: u32) {
        panic!("identity probing must not write hardware registers");
    }
}

#[test]
fn laptop_pci_identity_reaches_ada_firmware_selection_and_can_restart() {
    let bar0 = PciResourceBar {
        bar_index: 0,
        flags: 0,
        physical_address: 0xf600_0000,
        size: 0x0100_0000,
    };
    for device in [0x28a1, 0x28e1] {
        let mut adapter = GpuAdapter::new_added();
        for _ in 0..2 {
            let identity = adapter
                .start_with_mmio(bar0, PciResourceBar::default(), &LaptopMmio(device))
                .unwrap();
            assert_eq!(identity.arch_family, ArchFamily::Ada);
            assert_eq!(identity.gsp_firmware, Some("gsp_ga10x.bin"));
            assert_eq!(adapter.pci_device_id, device);
            assert_eq!(adapter.lifecycle, AdapterLifecycle::Started);
            adapter.stop();
            assert_eq!(adapter.lifecycle, AdapterLifecycle::Stopped);
        }
        adapter.remove();
        assert_eq!(adapter.lifecycle, AdapterLifecycle::Removed);
        assert!(adapter.identity.is_none());
    }
}

#[test]
fn unlisted_device_is_rejected_without_committing_adapter_state() {
    let mut adapter = GpuAdapter::new_added();
    let bar0 = PciResourceBar {
        size: 0x0100_0000,
        ..PciResourceBar::default()
    };
    assert_eq!(
        adapter.start_with_mmio(bar0, PciResourceBar::default(), &LaptopMmio(0xffff)),
        Err(NvStatus::NOT_SUPPORTED)
    );
    assert_eq!(adapter.lifecycle, AdapterLifecycle::Added);
    assert!(adapter.identity.is_none());
    assert_eq!(adapter.pci_device_id, 0);
}

#[test]
fn firmware_failures_restore_added_and_stopped_state_and_allow_retry() {
    let bar0 = PciResourceBar {
        size: 0x0100_0000,
        ..Default::default()
    };
    for stopped in [false, true] {
        for error in [
            NvStatus::NOT_SUPPORTED,
            NvStatus::OBJECT_NOT_FOUND,
            NvStatus::INSUFFICIENT_RESOURCES,
            NvStatus::TIMEOUT,
            NvStatus::INVALID_DATA,
        ] {
            let mut adapter = GpuAdapter::new_added();
            if stopped {
                adapter
                    .start_with_mmio(bar0, PciResourceBar::default(), &LaptopMmio(0x28e1))
                    .unwrap();
                adapter.stop();
            }
            let before = adapter;
            let mut calls = 0;
            assert_eq!(
                adapter.start_with_backend(
                    bar0,
                    PciResourceBar::default(),
                    PciResourceBar::default(),
                    &mut LaptopMmio(0x28a1),
                    |_, identity| {
                        calls += 1;
                        assert_eq!(identity.arch_family, ArchFamily::Ada);
                        Err(error)
                    },
                ),
                Err(error)
            );
            assert_eq!(calls, 1);
            assert_eq!(adapter, before);

            // A subsequent successful backend can commit the new identity.
            // This backend is synthetic and does not execute GPU firmware.
            adapter
                .start_with_backend(
                    bar0,
                    PciResourceBar::default(),
                    PciResourceBar::default(),
                    &mut LaptopMmio(0x28a1),
                    |_, _| Ok(()),
                )
                .unwrap();
            assert_eq!(adapter.lifecycle, AdapterLifecycle::Started);
            assert_eq!(adapter.pci_device_id, 0x28a1);
        }
    }
}

#[test]
fn invalid_identity_or_duplicate_start_never_invokes_the_backend() {
    let bar0 = PciResourceBar {
        size: 0x0100_0000,
        ..Default::default()
    };
    let mut adapter = GpuAdapter::new_added();
    let before = adapter;
    assert_eq!(
        adapter.start_with_backend(
            bar0,
            PciResourceBar::default(),
            PciResourceBar::default(),
            &mut LaptopMmio(0xffff),
            |_, _| panic!("backend must not run for an unlisted GPU"),
        ),
        Err(NvStatus::NOT_SUPPORTED)
    );
    assert_eq!(adapter, before);
    adapter
        .start_with_backend(
            bar0,
            PciResourceBar::default(),
            PciResourceBar::default(),
            &mut LaptopMmio(0x28a1),
            |_, _| Ok(()),
        )
        .unwrap();
    let running = adapter;
    assert_eq!(
        adapter.start_with_backend(
            bar0,
            PciResourceBar::default(),
            PciResourceBar::default(),
            &mut LaptopMmio(0x28a1),
            |_, _| panic!("backend must not run twice"),
        ),
        Err(NvStatus::STATE_IN_USE)
    );
    assert_eq!(adapter, running);
}
