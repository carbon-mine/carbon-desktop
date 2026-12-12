# SPDX-License-Identifier: Apache-2.0
# Contains source anchors from the gpui 0.2.2 crate. The copied crate retains LICENSE-APACHE.
from pathlib import Path
import sys

# Apply only to a throwaway copy of the locked crate. Fail on changed source.
root = Path(sys.argv[1]).resolve()
if root.name != "gpui-0.2.2" or ".cargo" in root.parts:
    raise SystemExit("Expected a disposable gpui-0.2.2 source copy outside the Cargo registry")

def replace(file, before, after):
    path = root / "src" / file
    source = path.read_text(encoding="utf-8")
    if source.count(before) != 1:
        raise ValueError(f"Unexpected GPUI source in {file}")
    path.write_text(source.replace(before, after), encoding="utf-8")

marker = "    /// Removes an image from the sprite atlas."
replace("window.rs", marker, """    /// Insert the single Windows research surface at this canvas's z order.
    #[cfg(windows)]
    pub fn paint_research_video(&mut self, bounds: Bounds<Pixels>) {
        self.invalidator.debug_assert_paint();
        let scale_factor = self.scale_factor();
        let content_mask = self.content_mask().scale(scale_factor);
        self.next_frame.scene.insert_primitive(crate::PaintSurface {
            order: 0,
            bounds: bounds.scale(scale_factor),
            content_mask,
        });
    }

""" + marker)
replace("platform/windows/directx_devices.rs", "            device_flags,",
        "            device_flags | windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_VIDEO_SUPPORT,")
replace("platform/windows/directx_renderer.rs", """        if surfaces.is_empty() {
            return Ok(());
        }
        Ok(())
""", """        unsafe extern "C" {
            fn carbon_research_surface(
                device: *mut std::ffi::c_void,
                context: *mut std::ffi::c_void,
                target: *mut std::ffi::c_void,
                bounds: *const i32,
                clip: *const i32,
            ) -> i32;
        }
        fn rect(bounds: Bounds<ScaledPixels>) -> [i32; 4] {
            [bounds.left().0.round() as i32, bounds.top().0.round() as i32,
             bounds.right().0.round() as i32, bounds.bottom().0.round() as i32]
        }
        for surface in surfaces {
            let bounds = rect(surface.bounds);
            let clip = rect(surface.content_mask.bounds);
            let status = unsafe {
                carbon_research_surface(
                    self.devices.device.as_raw(), self.devices.device_context.as_raw(),
                    self.resources.render_target.as_raw(), bounds.as_ptr(), clip.as_ptr(),
                )
            };
            // This experiment fails closed rather than painting a stale frame.
            anyhow::ensure!(status >= 0, "Windows research surface failed: {status:#x}");
        }
        Ok(())
""")
