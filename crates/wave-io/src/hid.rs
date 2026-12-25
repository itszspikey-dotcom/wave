//! Minimal pure-Rust HID layer on top of the Windows HID/SetupAPI functions.
//!
//! No C dependency: enumeration goes through SetupAPI, reports through
//! HidD_*/WriteFile. Handles are opened shared read/write so they coexist with
//! whatever vendor software the user still has running.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetHidGuid,
    HidD_GetManufacturerString, HidD_GetPreparsedData, HidD_GetProductString,
    HidD_GetSerialNumberString, HidD_SetFeature, HidD_SetOutputReport, HidP_GetCaps,
    HIDD_ATTRIBUTES, HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};

/// Everything we know about one HID top-level collection.
#[derive(Clone, Debug)]
pub struct HidDeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version: u16,
    pub usage_page: u16,
    pub usage: u16,
    /// Interface number parsed from `mi_XX` in the device path.
    pub interface: Option<u8>,
    /// Collection number parsed from `colXX` in the device path.
    pub collection: Option<u8>,
    pub input_len: u16,
    pub output_len: u16,
    pub feature_len: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
}

impl HidDeviceInfo {
    /// `048d:5711 mi1 col1 up 0001 u 00cc`
    pub fn short_id(&self) -> String {
        let iface = self
            .interface
            .map(|i| format!("mi{i}"))
            .unwrap_or_else(|| "mi?".into());
        let col = self
            .collection
            .map(|c| format!("col{c}"))
            .unwrap_or_else(|| "col?".into());
        format!(
            "{:04x}:{:04x} {:>3} {:>4} up {:04x} u {:04x}",
            self.vendor_id, self.product_id, iface, col, self.usage_page, self.usage
        )
    }
}

fn wide_to_string(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if end == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..end]);
    let s = s.trim_matches('\0').trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn parse_path_ids(path: &str) -> (Option<u8>, Option<u8>) {
    // `\\?\hid#vid_048d&pid_5711&mi_01&col02#...`
    let lower = path.to_ascii_lowercase();
    let mut interface = None;
    let mut collection = None;
    for part in lower.split('#') {
        for token in part.split('&') {
            if let Some(hex) = token.strip_prefix("mi_") {
                interface = u8::from_str_radix(&hex[..hex.len().min(2)], 16).ok();
            } else if let Some(hex) = token.strip_prefix("col") {
                collection = u8::from_str_radix(&hex[..hex.len().min(2)], 16).ok();
            }
        }
    }
    (interface, collection)
}

unsafe fn get_string(handle: HANDLE, which: StringKind) -> Option<String> {
    let mut buf = [0u16; 256];
    let ok = match which {
        StringKind::Manufacturer => unsafe {
            HidD_GetManufacturerString(
                handle,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 2) as u32,
            )
        },
        StringKind::Product => unsafe {
            HidD_GetProductString(
                handle,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 2) as u32,
            )
        },
        StringKind::Serial => unsafe {
            HidD_GetSerialNumberString(
                handle,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * 2) as u32,
            )
        },
    };
    if ok {
        wide_to_string(&buf)
    } else {
        None
    }
}

enum StringKind {
    Manufacturer,
    Product,
    Serial,
}

/// Raw handle wrapper. `Send` is fine: HID handles are kernel objects usable
/// from any thread.
pub struct HidHandle {
    handle: HANDLE,
    pub info: HidDeviceInfo,
}

// The raw handle is an owned kernel object; all access goes through handle APIs.
unsafe impl Send for HidHandle {}

impl HidHandle {
    pub fn open(info: &HidDeviceInfo) -> Result<Self, String> {
        let wide: Vec<u16> = info.path.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(format!(
                "CreateFileW failed for {} (err {})",
                info.path,
                unsafe { GetLastError() }
            ));
        }
        Ok(Self {
            handle,
            info: info.clone(),
        })
    }

    /// Sends a feature report. `buf` must include the report ID as byte 0 and
    /// should be `feature_len` bytes long.
    pub fn set_feature(&self, buf: &[u8]) -> Result<(), String> {
        let ok = unsafe {
            HidD_SetFeature(self.handle, buf.as_ptr() as *const c_void, buf.len() as u32)
        };
        if !ok {
            Err(format!("HidD_SetFeature failed (err {})", unsafe {
                GetLastError()
            }))
        } else {
            Ok(())
        }
    }

    /// Reads a feature report into `buf` (same layout as `set_feature`).
    pub fn get_feature(&self, buf: &mut [u8]) -> Result<(), String> {
        let ok = unsafe {
            HidD_GetFeature(
                self.handle,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
            )
        };
        if !ok {
            Err(format!("HidD_GetFeature failed (err {})", unsafe {
                GetLastError()
            }))
        } else {
            Ok(())
        }
    }

    /// Sends an output report synchronously via HidD_SetOutputReport.
    pub fn set_output(&self, buf: &[u8]) -> Result<(), String> {
        let ok = unsafe {
            HidD_SetOutputReport(self.handle, buf.as_ptr() as *const c_void, buf.len() as u32)
        };
        if !ok {
            Err(format!("HidD_SetOutputReport failed (err {})", unsafe {
                GetLastError()
            }))
        } else {
            Ok(())
        }
    }

    /// Reads one input report through the interrupt-in pipe (`ReadFile`).
    pub fn read(&self, buf: &mut [u8], timeout_ms: u32) -> Result<usize, String> {
        let started = std::time::Instant::now();
        loop {
            let mut got = 0u32;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut got,
                    ptr::null_mut(),
                )
            };
            if ok != 0 {
                return Ok(got as usize);
            }
            let err = unsafe { GetLastError() };
            // ERROR_IO_PENDING (997) / ERROR_SEM_TIMEOUT (121) can happen if the
            // handle were overlapped or the device stalls. Retry briefly.
            if (err == 997 || err == 121) && started.elapsed().as_millis() < timeout_ms as u128 {
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            return Err(format!("ReadFile failed (err {err})"));
        }
    }

    /// Writes an output report through the interrupt-out pipe (`WriteFile`).
    pub fn write(&self, buf: &[u8]) -> Result<usize, String> {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                self.handle,
                buf.as_ptr(),
                buf.len() as u32,
                &mut written,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            Err(format!("WriteFile failed (err {})", unsafe {
                GetLastError()
            }))
        } else {
            Ok(written as usize)
        }
    }
}

impl Drop for HidHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

/// Enumerates every present HID collection. Devices that cannot be opened are
/// skipped (with the error printed when `verbose` is on).
pub fn enumerate(verbose: bool) -> Vec<HidDeviceInfo> {
    let mut out = Vec::new();
    unsafe {
        let mut guid = windows_sys::core::GUID::from_u128(0);
        HidD_GetHidGuid(&mut guid);

        let devs = SetupDiGetClassDevsW(
            &guid,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if devs == -1isize {
            eprintln!("SetupDiGetClassDevsW failed (err {})", GetLastError());
            return out;
        }

        let mut index = 0u32;
        loop {
            let mut iface_data: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            iface_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            let ok = SetupDiEnumDeviceInterfaces(devs, ptr::null(), &guid, index, &mut iface_data);
            if ok == 0 {
                break;
            }
            index += 1;

            let mut required = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                devs,
                &iface_data,
                ptr::null_mut(),
                0,
                &mut required,
                ptr::null_mut(),
            );
            if required == 0 {
                continue;
            }
            let mut detail_buf = vec![0u8; required as usize];
            let detail = detail_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let ok = SetupDiGetDeviceInterfaceDetailW(
                devs,
                &iface_data,
                detail,
                required,
                &mut required,
                ptr::null_mut(),
            );
            if ok == 0 {
                continue;
            }
            // DevicePath is a NUL-terminated UTF-16 string inside the struct.
            let path_ptr = ptr::addr_of!((*detail).DevicePath) as *const u16;
            let mut len = 0usize;
            while *path_ptr.add(len) != 0 {
                len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len));
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

            let handle = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                if verbose {
                    eprintln!("skip {path}: CreateFileW err {}", GetLastError());
                }
                continue;
            }

            let mut attrs: HIDD_ATTRIBUTES = std::mem::zeroed();
            attrs.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
            if !HidD_GetAttributes(handle, &mut attrs) {
                CloseHandle(handle);
                continue;
            }

            let mut preparsed: PHIDP_PREPARSED_DATA = 0;
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            let have_caps = if HidD_GetPreparsedData(handle, &mut preparsed) {
                let r = HidP_GetCaps(preparsed, &mut caps);
                HidD_FreePreparsedData(preparsed);
                r >= 0
            } else {
                false
            };
            if !have_caps {
                CloseHandle(handle);
                continue;
            }

            let manufacturer = get_string(handle, StringKind::Manufacturer);
            let product = get_string(handle, StringKind::Product);
            let serial = get_string(handle, StringKind::Serial);
            CloseHandle(handle);

            let (interface, collection) = parse_path_ids(&path);
            out.push(HidDeviceInfo {
                path,
                vendor_id: attrs.VendorID,
                product_id: attrs.ProductID,
                version: attrs.VersionNumber,
                usage_page: caps.UsagePage,
                usage: caps.Usage,
                interface,
                collection,
                input_len: caps.InputReportByteLength,
                output_len: caps.OutputReportByteLength,
                feature_len: caps.FeatureReportByteLength,
                manufacturer,
                product,
                serial,
            });
        }
        SetupDiDestroyDeviceInfoList(devs);
    }

    out.sort_by(|a, b| {
        (
            a.vendor_id,
            a.product_id,
            a.interface,
            a.collection,
            &a.path,
        )
            .cmp(&(
                b.vendor_id,
                b.product_id,
                b.interface,
                b.collection,
                &b.path,
            ))
    });
    out
}
