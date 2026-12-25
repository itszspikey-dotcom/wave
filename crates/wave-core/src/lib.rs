//! wave-core: the engine's shared model. No I/O, no UI.

pub mod arrange;
pub mod color;
pub mod layout;
pub mod mailbox;
pub mod source;

pub use color::Rgb;
pub use layout::{
    channel_config_key, ChannelDescriptor, ChannelLayout, ComponentPlacement, DeviceDescriptor,
    DeviceLayout, Layout, LayoutConfig, LayoutPresetStore, LedSlot, PlacementShape, SamplePoint,
    CANVAS_H, CANVAS_W,
};
pub use mailbox::{Latest, WaitOutcome};
pub use source::{Frame, FrameInfo, FrameSource, NativeEffect};
