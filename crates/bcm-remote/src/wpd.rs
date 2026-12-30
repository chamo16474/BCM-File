// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Devices as Windows sees them. Its class "PortableDeviceFTM" may be used from every thread.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::{E_ACCESSDENIED, FILETIME, PROPERTYKEY, SYSTEMTIME};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage, CoTaskMemAlloc, CoTaskMemFree,
    IStream, STGC_DEFAULT, STGM_READ,
};
use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};
use windows::Win32::System::Variant::{VT_DATE, VT_ERROR, VT_LPWSTR, VariantTimeToSystemTime};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PWSTR};

use crate::phone::{Device, Found, Phone, kind_of};
use crate::storage::{Give, Item, Take, changed};
use crate::{Error, Result};

const PART: usize = 256 * 1024;

fn problem(error: windows::core::Error) -> Error {
    // The numbers of Windows behind the general form for them.
    match error.code() {
        E_ACCESSDENIED => Error::Denied,
        HRESULT(code) => match code as u32 {
            0x8007_0002 | 0x8007_0490 => Error::NotFound,
            0x8007_001f | 0x8007_048f | 0x802a_0002 => Error::Ended(
                "the device is not there. Unlock it, and choose \"File transfer\" on it".into(),
            ),
            0x8007_0070 => Error::Refused("it is full".to_owned()),
            0x8007_0032 => Error::Refused("it cannot do this".to_owned()),
            0x8007_00aa => Error::Refused("it is busy".to_owned()),
            _ => Error::Refused(error.message()),
        },
    }
}

fn create<T: Interface>(class: &GUID) -> Result<T> {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        // Threads that did not choose anything else then belong to the shared "apartment".
        // SAFETY: no arguments. It is never given back.
        let _ = unsafe { CoIncrementMTAUsage() };
    });
    // SAFETY: the class and the interface belong together.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }.map_err(problem)
}

/// Text that Windows has allocated for us.
fn take(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: ends with zero, and is freed once.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.as_ptr().cast()));
        copy
    }
}

/// Names that can be a part of a path. Two devices of the same name get numbers.
fn unique(name: &str, taken: &[(String, String)]) -> String {
    let good: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let good = match good.trim().trim_end_matches('.') {
        "" => "Device",
        good => good,
    };
    let is_free = |name: &str| !taken.iter().any(|(one, _)| one.eq_ignore_ascii_case(name));
    let mut names = (1..).map(|number| match number {
        1 => good.to_owned(),
        number => format!("{good} ({number})"),
    });
    names.find(|name| is_free(name)).unwrap_or_default()
}

/// Names of the devices, with their identities.
fn devices() -> Result<Vec<(String, String)>> {
    let manager: IPortableDeviceManager = create(&PortableDeviceManager)?;
    let mut count = 0;
    // SAFETY: without a list, it only tells the number.
    unsafe {
        let _ = manager.RefreshDeviceList();
        manager
            .GetDevices(std::ptr::null_mut(), &mut count)
            .map_err(problem)?;
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut ids = vec![PWSTR::null(); count as usize];
    // SAFETY: the list has room for `count` texts.
    unsafe { manager.GetDevices(ids.as_mut_ptr(), &mut count) }.map_err(problem)?;
    let mut devices = Vec::new();
    for id in ids.into_iter().take(count as usize).map(take) {
        // USB sticks and cards are here, too, but they have a drive letter.
        if id.to_lowercase().contains("wpdbusenum") {
            continue;
        }
        let device = HSTRING::from(&id);
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: the buffer has the length that is given.
        let named = unsafe {
            manager.GetDeviceFriendlyName(&device, PWSTR(name.as_mut_ptr()), &mut length)
        };
        let end = name.iter().position(|unit| *unit == 0).unwrap_or(0);
        let name = match named {
            Ok(()) => String::from_utf16_lossy(&name[..end]),
            Err(_) => String::new(),
        };
        devices.push((unique(&name, &devices), id));
    }
    Ok(devices)
}

/// The names of all phones, cameras and players that are connected now.
pub fn phones() -> Vec<String> {
    let devices = devices().unwrap_or_default();
    devices.into_iter().map(|(name, _)| name).collect()
}

pub fn open(name: &str) -> Result<Phone<Real>> {
    let mut devices = devices()?.into_iter();
    let Some((_, id)) = devices.find(|(one, _)| one.eq_ignore_ascii_case(name)) else {
        let text = "the device is not connected. Unlock it, and choose \"File transfer\" on it";
        return Err(Error::Ended(text.to_owned()));
    };
    let client = values()?;
    let id = HSTRING::from(id);
    let name = HSTRING::from("BCM Files");
    // SAFETY: all texts outlive the calls.
    let real = unsafe {
        let device: IPortableDevice = create(&PortableDeviceFTM)?;
        client
            .SetStringValue(&WPD_CLIENT_NAME, &name)
            .map_err(problem)?;
        for key in [
            WPD_CLIENT_MAJOR_VERSION,
            WPD_CLIENT_MINOR_VERSION,
            WPD_CLIENT_REVISION,
        ] {
            client.SetUnsignedIntegerValue(&key, 1).map_err(problem)?;
        }
        device.Open(&id, &client).map_err(problem)?;
        let content = device.Content().map_err(problem)?;
        let properties = content.Properties().map_err(problem)?;
        let keys: IPortableDeviceKeyCollection = create(&PortableDeviceKeyCollection)?;
        for key in [
            WPD_OBJECT_NAME,
            WPD_OBJECT_ORIGINAL_FILE_NAME,
            WPD_OBJECT_SIZE,
            WPD_OBJECT_CONTENT_TYPE,
            WPD_OBJECT_DATE_MODIFIED,
            WPD_FUNCTIONAL_OBJECT_CATEGORY,
            WPD_STORAGE_CAPACITY,
            WPD_STORAGE_FREE_SPACE_IN_BYTES,
        ] {
            keys.Add(&key).map_err(problem)?;
        }
        Real {
            content,
            properties,
            keys,
            _device: device,
        }
    };
    Ok(Phone::new(real))
}

fn values() -> Result<IPortableDeviceValues> {
    create(&PortableDeviceValues)
}

pub struct Real {
    content: IPortableDeviceContent,
    properties: IPortableDeviceProperties,
    keys: IPortableDeviceKeyCollection,
    _device: IPortableDevice,
}

// SAFETY: "PortableDeviceFTM" and what it gives out may be used from every thread of the shared
// "apartment". Only one thread at a time has the value.
unsafe impl Send for Real {}

/// The devices tell the time of the place where they are, like Windows itself.
fn time_of(value: &PROPVARIANT) -> Option<SystemTime> {
    // SAFETY: the type says which part of the union is used. All pointers are to locals.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        if inner.vt != VT_DATE {
            return None;
        }
        let (mut here, mut utc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        let mut time = FILETIME::default();
        if VariantTimeToSystemTime(inner.Anonymous.date, &mut here) == 0 {
            return None;
        }
        TzSpecificLocalTimeToSystemTime(None, &here, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut time).ok()?;
        let ticks = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
        // From 1601 to 1970.
        let ticks = ticks.checked_sub(116_444_736_000_000_000)?;
        Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks.checked_mul(100)?))
    }
}

impl Real {
    /// `None` for things that are not files, such as the settings of a camera.
    fn describe(&self, id: &str, at_top: bool) -> Option<Found> {
        // SAFETY: the text outlives the call, and all keys are constants.
        unsafe {
            let values = self
                .properties
                .GetValues(&HSTRING::from(id), &self.keys)
                .ok()?;
            let text = |key: &PROPERTYKEY| values.GetStringValue(key).map(take).unwrap_or_default();
            let kind = values.GetGuidValue(&WPD_OBJECT_CONTENT_TYPE).ok()?;
            let is_place = kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            if at_top {
                let category = values.GetGuidValue(&WPD_FUNCTIONAL_OBJECT_CATEGORY).ok();
                if !is_place || category != Some(WPD_FUNCTIONAL_CATEGORY_STORAGE) {
                    return None;
                }
            }
            let name = match (text(&WPD_OBJECT_ORIGINAL_FILE_NAME), at_top) {
                (name, false) if !name.is_empty() => name,
                _ => text(&WPD_OBJECT_NAME),
            };
            let folder = is_place || kind == WPD_CONTENT_TYPE_FOLDER;
            let modified = values.GetValue(&WPD_OBJECT_DATE_MODIFIED).ok();
            let number = |key: &PROPERTYKEY| values.GetUnsignedLargeIntegerValue(key);
            let size = number(&WPD_OBJECT_SIZE);
            // Not every device tells it.
            let room = number(&WPD_STORAGE_FREE_SPACE_IN_BYTES)
                .ok()
                .zip(number(&WPD_STORAGE_CAPACITY).ok())
                .filter(|(_, total)| at_top && *total > 0);
            Some(Found {
                id: id.to_owned(),
                item: Item {
                    name,
                    kind: kind_of(folder),
                    size: if folder { 0 } else { size.unwrap_or(0) },
                    modified: modified.as_ref().and_then(time_of),
                    leads_to_folder: folder,
                    room,
                },
            })
        }
    }

    fn new_item(&self, parent: &str, name: &str) -> Result<IPortableDeviceValues> {
        let values = values()?;
        // SAFETY: the texts outlive the calls.
        unsafe {
            let (parent, name) = (HSTRING::from(parent), HSTRING::from(name));
            let set = |key, text: &HSTRING| values.SetStringValue(key, text).map_err(problem);
            set(&WPD_OBJECT_PARENT_ID, &parent)?;
            set(&WPD_OBJECT_NAME, &name)?;
            set(&WPD_OBJECT_ORIGINAL_FILE_NAME, &name)?;
        }
        Ok(values)
    }
}

impl Device for Real {
    fn children(&self, id: &str) -> Result<Vec<Found>> {
        let at_top = id == "DEVICE";
        let parent = HSTRING::from(id);
        // SAFETY: the text outlives the call.
        let list = unsafe { self.content.EnumObjects(0, &parent, None) }.map_err(problem)?;
        let mut found = Vec::new();
        loop {
            let mut ids = [PWSTR::null(); 64];
            let mut count = 0;
            // SAFETY: the list has room for as many as it says.
            unsafe { list.Next(&mut ids, &mut count) }
                .ok()
                .map_err(problem)?;
            if count == 0 {
                break;
            }
            let ids = ids.into_iter().take(count as usize).map(take);
            found.extend(ids.filter_map(|id| self.describe(&id, at_top)));
        }
        if at_top && found.is_empty() {
            let text = "the device shows nothing. Unlock it, and choose \"File transfer\" on it";
            return Err(Error::Refused(text.to_owned()));
        }
        Ok(found)
    }

    fn read(&self, id: &str, take: Take) -> Result<()> {
        let id = HSTRING::from(id);
        let (mut size, mut stream) = (0, None::<IStream>);
        // SAFETY: all pointers are to locals, and the text outlives the call.
        unsafe {
            let resources = self.content.Transfer().map_err(problem)?;
            let key = &WPD_RESOURCE_DEFAULT;
            let opened = resources.GetStream(&id, key, STGM_READ.0, &mut size, &mut stream);
            opened.map_err(problem)?;
        }
        let stream = stream.ok_or(Error::NotUnderstood)?;
        let mut buffer = vec![0u8; (size as usize).clamp(64 * 1024, 4 << 20)];
        loop {
            let mut count = 0;
            let place = buffer.as_mut_ptr().cast::<c_void>();
            // SAFETY: the buffer has that many bytes.
            let read = unsafe { stream.Read(place, buffer.len() as u32, Some(&mut count)) };
            read.ok().map_err(problem)?;
            if count == 0 {
                return Ok(());
            }
            take(&buffer[..count as usize])?;
        }
    }

    fn make_folder(&self, parent: &str, name: &str) -> Result<()> {
        let values = self.new_item(parent, name)?;
        let mut id = PWSTR::null();
        // SAFETY: all pointers are to locals.
        unsafe {
            let folder = &WPD_CONTENT_TYPE_FOLDER;
            let set = values.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, folder);
            set.map_err(problem)?;
            let made = self
                .content
                .CreateObjectWithPropertiesOnly(&values, &mut id);
            made.map_err(problem)?;
        }
        take(id);
        Ok(())
    }

    fn write(&self, parent: &str, name: &str, size: u64, give: Give) -> Result<()> {
        let values = self.new_item(parent, name)?;
        let (mut best, mut stream) = (0, None::<IStream>);
        // SAFETY: all pointers are to locals, or null where it is allowed.
        unsafe {
            values
                .SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size)
                .map_err(problem)?;
            for (key, value) in [
                (&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_GENERIC_FILE),
                (&WPD_OBJECT_FORMAT, &WPD_OBJECT_FORMAT_UNSPECIFIED),
            ] {
                values.SetGuidValue(key, value).map_err(problem)?;
            }
            let null = std::ptr::null_mut();
            let made = self.content.CreateObjectWithPropertiesAndData(
                &values,
                &mut stream,
                &mut best,
                null,
            );
            made.map_err(problem)?;
        }
        let stream = stream.ok_or(Error::NotUnderstood)?;
        let mut buffer = vec![0u8; (best as usize).clamp(PART, 4 << 20)];
        let mut total = 0;
        // Until the end is confirmed, the device keeps nothing.
        loop {
            let count = give(&mut buffer)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > size {
                return Err(changed());
            }
            let mut data = &buffer[..count];
            while !data.is_empty() {
                let mut written = 0;
                let place = data.as_ptr().cast();
                // SAFETY: the buffer has that many bytes.
                let result = unsafe { stream.Write(place, data.len() as u32, Some(&mut written)) };
                result.ok().map_err(problem)?;
                if written == 0 {
                    return Err(Error::Refused("it takes no more data".to_owned()));
                }
                data = &data[written as usize..];
            }
        }
        if total != size {
            return Err(changed());
        }
        // SAFETY: no pointers.
        unsafe { stream.Commit(STGC_DEFAULT) }.map_err(problem)
    }

    fn delete(&self, id: &str) -> Result<()> {
        let list: IPortableDevicePropVariantCollection =
            create(&PortableDevicePropVariantCollection)?;
        let id = text_value(id)?;
        let mut results = None;
        // SAFETY: the value outlives the call, which copies it.
        unsafe {
            list.Add(&id).map_err(problem)?;
            let how = PORTABLE_DEVICE_DELETE_NO_RECURSION.0 as u32;
            let deleted = self.content.Delete(how, &list, &mut results);
            deleted.map_err(problem)?;
        }
        // The call itself succeeds even if the device has refused.
        let Some(results) = results else {
            return Ok(());
        };
        let mut count = 0;
        // SAFETY: the number and the value live through the calls.
        unsafe {
            // The bindings call these "const", but Windows writes to them.
            let place = (&raw mut count).cast_const();
            results.GetCount(place).map_err(problem)?;
            for index in 0..count {
                let mut result = PROPVARIANT::default();
                let place = (&raw mut result).cast_const();
                results.GetAt(index, place).map_err(problem)?;
                refusal(&result).map_err(problem)?;
            }
        }
        Ok(())
    }

    fn rename(&self, id: &str, name: &str) -> Result<()> {
        let values = values()?;
        let (id, name) = (HSTRING::from(id), HSTRING::from(name));
        // SAFETY: the texts outlive the calls.
        unsafe {
            let key = &WPD_OBJECT_ORIGINAL_FILE_NAME;
            values.SetStringValue(key, &name).map_err(problem)?;
            let results = self.properties.SetValues(&id, &values).map_err(problem)?;
            // The call itself succeeds even if the device has refused.
            match results.GetErrorValue(key) {
                Ok(code) => code.ok().map_err(problem),
                Err(_) => Ok(()),
            }
        }
    }
}

/// What a device says about one of several objects.
fn refusal(result: &PROPVARIANT) -> windows::core::Result<()> {
    // SAFETY: the kind tells which value is there.
    unsafe {
        let inner = &*result.Anonymous.Anonymous;
        match inner.vt {
            VT_ERROR => HRESULT(inner.Anonymous.scode).ok(),
            _ => Ok(()),
        }
    }
}

fn text_value(text: &str) -> Result<PROPVARIANT> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut value = PROPVARIANT::default();
    // SAFETY: the memory has room for all units, and the value frees it when it is dropped.
    unsafe {
        let copy = CoTaskMemAlloc(size_of_val(&units[..])).cast::<u16>();
        if copy.is_null() {
            return Err(Error::Local("there is not enough memory".to_owned()));
        }
        copy.copy_from_nonoverlapping(units.as_ptr(), units.len());
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(copy);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_have_usable_and_different_names() {
        let mut taken = Vec::new();
        for (name, expected) in [
            ("Galaxy S24", "Galaxy S24"),
            ("galaxy s24", "galaxy s24 (2)"),
            ("a/b:c", "a b c"),
            ("  ", "Device"),
        ] {
            let name = unique(name, &taken);
            assert_eq!(name, expected);
            assert!(crate::server::is_usable(&name));
            taken.push((name, String::new()));
        }
    }

    #[test]
    fn a_refused_delete_is_an_error() {
        let answer = |code: HRESULT| {
            let mut value = PROPVARIANT::default();
            // SAFETY: a number needs no memory of its own.
            unsafe {
                let inner = &mut *value.Anonymous.Anonymous;
                inner.vt = VT_ERROR;
                inner.Anonymous.scode = code.0;
            }
            refusal(&value)
        };
        assert!(answer(HRESULT(0)).is_ok());
        assert_eq!(answer(E_ACCESSDENIED).unwrap_err().code(), E_ACCESSDENIED);
        assert!(refusal(&PROPVARIANT::default()).is_ok());
    }

    /// Asks the real Windows, which has no device, or some.
    #[test]
    fn windows_is_asked_for_devices() {
        for name in phones() {
            assert!(crate::server::is_usable(&name));
        }
        let error = open("No device has this name").err().unwrap();
        assert!(error.to_string().contains("not connected"), "{error}");
        let value = text_value("o1").unwrap();
        assert_eq!(value.to_string(), "o1");
        // SAFETY: the text belongs to the value.
        let text = unsafe { value.Anonymous.Anonymous.Anonymous.pwszVal.to_string() };
        assert_eq!(text.unwrap(), "o1");
    }
}
