//! A flow as the window sees it: the node kinds the palette and the inspector draw, and a run's
//! events, are `preman-flow`'s own (`kind` and `wire`), re-exported here so the engine depends on
//! no front end.

pub use preman_flow::kind::{
    Behaviour, DynamicPorts, FieldKind, FieldSpec, KindDescriptor, PaletteGroup, PortRole, PortSide, PortSource,
    PortSpec,
};
pub use preman_flow::wire::{
    Canceller, DropKind, FailedTest, FiringStatus, FlowEnvelope, FlowEvent, FlowOutcomeWire, ItemPreview, Level,
    Listening, MissReason, NamedPacket, NodeErrorWire, NodeId, NodeName, PacketId, PacketRef, PortId, Record,
    StopReason, StuckCause, Verdict, Waited, duration, emitted, lineage,
};
