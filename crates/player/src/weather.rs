use xo_protocol::{
    GamePacket, WORLD_EVENT_START_RAIN, WORLD_EVENT_START_THUNDER, WORLD_EVENT_STOP_RAIN,
    WORLD_EVENT_STOP_THUNDER, WorldEvent,
};

const STRENGTH: i32 = 50_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Weather {
    #[default]
    Clear,
    Rain,
    Thunder,
}

impl Weather {
    pub(crate) fn packets(self) -> [GamePacket; 2] {
        let rain = match self {
            Self::Clear => (WORLD_EVENT_STOP_RAIN, 0),
            Self::Rain | Self::Thunder => (WORLD_EVENT_START_RAIN, STRENGTH),
        };
        let thunder = match self {
            Self::Clear | Self::Rain => (WORLD_EVENT_STOP_THUNDER, 0),
            Self::Thunder => (WORLD_EVENT_START_THUNDER, STRENGTH),
        };
        [rain, thunder].map(|(event, data)| {
            GamePacket::WorldEvent(WorldEvent {
                event,
                position: [0.0; 3],
                data,
            })
        })
    }
}
