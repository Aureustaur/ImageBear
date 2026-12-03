//! Photoshop CS6/CC Frame Animation timeline data model (frames, delays, loop counts, onion skin).

use serde::{Deserialize, Serialize};

use crate::layer::LayerId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationLoop {
    #[default]
    Forever,
    Once,
    Count(u16),
}

impl AnimationLoop {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Forever => "Forever",
            Self::Once => "Once",
            Self::Count(_) => "Custom Count",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationFrame {
    pub id: u64,
    pub delay_ms: u32,
    pub visible_layers: Vec<LayerId>,
}

impl AnimationFrame {
    pub fn new(id: u64, delay_ms: u32, visible_layers: Vec<LayerId>) -> Self {
        Self {
            id,
            delay_ms: delay_ms.clamp(20, 60_000),
            visible_layers,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimationTimeline {
    pub frames: Vec<AnimationFrame>,
    pub active_frame: usize,
    pub loop_mode: AnimationLoop,
    pub onion_skin: bool,
    next_frame_id: u64,
}

impl Default for AnimationTimeline {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            active_frame: 0,
            loop_mode: AnimationLoop::Forever,
            onion_skin: false,
            next_frame_id: 1,
        }
    }
}

impl AnimationTimeline {
    #[inline]
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    #[inline]
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_frame_id.max(1);
        self.next_frame_id = id + 1;
        id
    }

    pub fn reset_next_id_from_frames(&mut self) {
        let max_id = self.frames.iter().map(|f| f.id).max().unwrap_or(0);
        self.next_frame_id = max_id + 1;
    }
}
