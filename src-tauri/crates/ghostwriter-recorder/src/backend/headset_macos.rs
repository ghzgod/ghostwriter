//! CoreAudio lookups on macOS: the output half of a Bluetooth headset (used
//! by `take_headset`, since playing output is what moves a headset to this
//! Mac) and a device's transport, rate and volume.

use std::{ffi::c_void, mem::size_of, ptr};

use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyRelatedDevices,
    kAudioDevicePropertyStreams, kAudioDevicePropertyTransportType,
    kAudioDevicePropertyVolumeScalar, kAudioDeviceTransportTypeAggregate,
    kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE,
    kAudioDeviceTransportTypeBuiltIn, kAudioDeviceTransportTypeUSB,
    kAudioDeviceTransportTypeVirtual, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};

use crate::{InputTraits, TransportKind};

/// One CoreAudio object (a device, or the system object) to read from.
#[derive(Clone, Copy)]
struct Node(AudioObjectID);

/// A property address under construction.
#[derive(Clone, Copy)]
struct Query {
    selector: u32,
    scope: u32,
    element: u32,
}

impl Query {
    fn global(selector: u32) -> Self {
        Query {
            selector,
            scope: kAudioObjectPropertyScopeGlobal,
            element: kAudioObjectPropertyElementMain,
        }
    }

    fn in_scope(self, scope: u32) -> Self {
        Query { scope, ..self }
    }

    fn element(self, element: u32) -> Self {
        Query { element, ..self }
    }

    fn address(self) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            mSelector: self.selector,
            mScope: self.scope,
            mElement: self.element,
        }
    }
}

impl Node {
    fn system() -> Self {
        Node(kAudioObjectSystemObject as AudioObjectID)
    }

    /// Reads a plain fixed-size value; `None` on any status or size mismatch.
    fn plain<T: Default + Copy>(self, q: Query) -> Option<T> {
        let addr = q.address();
        let mut slot = T::default();
        let mut len = size_of::<T>() as u32;
        // SAFETY: `slot` has room for the `len` bytes CoreAudio may write.
        let status = unsafe {
            AudioObjectGetPropertyData(
                self.0,
                (&addr).into(),
                0,
                ptr::null(),
                (&mut len).into(),
                ptr::NonNull::from(&mut slot).cast::<c_void>(),
            )
        };
        (status == 0 && len as usize == size_of::<T>()).then_some(slot)
    }

    /// Reads a property that is an array of object ids.
    fn id_list(self, q: Query) -> Vec<Node> {
        let addr = q.address();
        let mut bytes = 0u32;
        // SAFETY: both pointers refer to locals that outlive the call.
        let sized = unsafe {
            AudioObjectGetPropertyDataSize(
                self.0,
                (&addr).into(),
                0,
                ptr::null(),
                (&mut bytes).into(),
            )
        };
        if sized != 0 || bytes == 0 {
            return vec![];
        }
        let width = size_of::<AudioObjectID>();
        let mut ids = vec![0 as AudioObjectID; bytes as usize / width];
        let mut len = (ids.len() * width) as u32;
        // SAFETY: `ids` holds `len` writable bytes; CoreAudio reports how
        // many it filled back through `len`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                self.0,
                (&addr).into(),
                0,
                ptr::null(),
                (&mut len).into(),
                ptr::NonNull::from(&mut ids[0]).cast::<c_void>(),
            )
        };
        if status != 0 {
            return vec![];
        }
        ids.truncate(len as usize / width);
        ids.into_iter().map(Node).collect()
    }

    fn uid(self) -> Option<String> {
        let addr = Query::global(kAudioDevicePropertyDeviceUID).address();
        let mut raw: *mut CFString = ptr::null_mut();
        let mut len = size_of::<*mut CFString>() as u32;
        // SAFETY: the property is a CFString pointer returned retained (+1).
        let status = unsafe {
            AudioObjectGetPropertyData(
                self.0,
                (&addr).into(),
                0,
                ptr::null(),
                (&mut len).into(),
                ptr::NonNull::from(&mut raw).cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        let owned = ptr::NonNull::new(raw)?;
        // SAFETY: non-null and owned under the create rule.
        let text = unsafe { CFRetained::from_raw(owned) };
        Some(text.to_string())
    }

    fn transport(self) -> Option<u32> {
        self.plain(Query::global(kAudioDevicePropertyTransportType))
    }

    fn is_bluetooth(self) -> bool {
        matches!(
            self.transport(),
            Some(t) if t == kAudioDeviceTransportTypeBluetooth
                || t == kAudioDeviceTransportTypeBluetoothLE
        )
    }

    fn has_output_streams(self) -> bool {
        let q =
            Query::global(kAudioDevicePropertyStreams).in_scope(kAudioObjectPropertyScopeOutput);
        !self.id_list(q).is_empty()
    }
}

fn every_device() -> Vec<Node> {
    Node::system().id_list(Query::global(kAudioHardwarePropertyDevices))
}

fn find_by_uid(uid: &str) -> Option<Node> {
    every_device()
        .into_iter()
        .find(|d| d.uid().is_some_and(|u| u == uid))
}

/// The UID of the output device that belongs to the Bluetooth headset whose
/// microphone has UID `input_uid`; `None` if that is not a Bluetooth device
/// or no matching output exists.
pub(crate) fn bluetooth_output_uid(input_uid: &str) -> Option<String> {
    let Some(mic) = find_by_uid(input_uid) else {
        log::debug!("take_headset: no CoreAudio device has UID {input_uid:?}");
        return None;
    };
    if !mic.is_bluetooth() {
        log::debug!("take_headset: {input_uid:?} is not a Bluetooth device");
        return None;
    }
    let is_partner = |d: &Node| d.0 != mic.0 && d.is_bluetooth() && d.has_output_streams();

    // The documented relation first.
    let related = mic.id_list(Query::global(kAudioDevicePropertyRelatedDevices));
    if let Some(uid) = related
        .iter()
        .filter(|d| is_partner(d))
        .find_map(|d| d.uid())
    {
        return Some(uid);
    }

    // Otherwise both UIDs share a Bluetooth address and differ in their
    // ":input" / ":output" suffix.
    let found = input_uid.rsplit_once(':').and_then(|(address, _)| {
        every_device()
            .iter()
            .filter(|d| is_partner(d))
            .filter_map(|d| d.uid())
            .find(|u| matches!(u.rsplit_once(':'), Some((a, _)) if a == address))
    });
    if found.is_none() {
        log::debug!("take_headset: found no output device for {input_uid:?}");
    }
    found
}

fn kind_of(transport: u32) -> TransportKind {
    let table = [
        (kAudioDeviceTransportTypeBuiltIn, TransportKind::BuiltIn),
        (kAudioDeviceTransportTypeUSB, TransportKind::Usb),
        (kAudioDeviceTransportTypeBluetooth, TransportKind::Bluetooth),
        (
            kAudioDeviceTransportTypeBluetoothLE,
            TransportKind::Bluetooth,
        ),
        (kAudioDeviceTransportTypeAggregate, TransportKind::Aggregate),
        (kAudioDeviceTransportTypeVirtual, TransportKind::Virtual),
    ];
    table
        .iter()
        .find(|(code, _)| *code == transport)
        .map_or(TransportKind::Other, |(_, kind)| *kind)
}

/// Transport, nominal rate and OS input volume of the device with UID
/// `input_uid`; `None` when no device has that UID.
pub(crate) fn input_traits(input_uid: &str) -> Option<InputTraits> {
    let dev = find_by_uid(input_uid)?;
    let volume_at = |element: u32| {
        dev.plain::<f32>(
            Query::global(kAudioDevicePropertyVolumeScalar)
                .in_scope(kAudioObjectPropertyScopeInput)
                .element(element),
        )
    };
    // The main element if present, else the mean of channels 1 and 2.
    let volume = volume_at(kAudioObjectPropertyElementMain).or_else(|| {
        let found: Vec<f32> = [1, 2].into_iter().filter_map(volume_at).collect();
        match found.len() {
            0 => None,
            n => Some(found.iter().sum::<f32>() / n as f32),
        }
    });
    Some(InputTraits {
        transport: dev.transport().map_or_else(TransportKind::default, kind_of),
        nominal_rate_hz: dev
            .plain::<f64>(Query::global(kAudioDevicePropertyNominalSampleRate))
            .filter(|hz| *hz > 0.0),
        volume: volume.map(|v| v.clamp(0.0, 1.0)),
    })
}
