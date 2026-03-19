// HYPE/src/signals/mod.rs
//! Signal-Architektur — 3-Ebenen-Modell für HYPE
//!
//! Struktur → Zustand (WANN ist Bewegung unvermeidlich?)
//! Trigger  → Ereignis (JETZT bewegt es sich)
//! Confirmation → Filter (Ist diese Bewegung handelbar?)

pub mod structure;
pub mod trigger;
pub mod confirmation;

// Re-exports für bequemen Zugriff
pub use structure::{StructureSignals, StructureConfig};
pub use trigger::{TriggerSignals, TriggerConfig, DualZScore};
pub use confirmation::{ConfirmationChecks, ConfirmationConfig};

/// Kombinierte Signal-Entscheidung für Entry
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalDecision {
    /// Alle 3 Ebenen positiv → Entry erlaubt
    Enter,
    /// Struktur ok, aber Trigger fehlt → Warten
    Wait,
    /// Confirmation fehlgeschlagen → Skip
    Skip,
    /// Ghost-Direction toxisch → Defensiv quoten
    Defensive,
}

impl SignalDecision {
    pub fn should_enter(&self) -> bool {
        matches!(self, SignalDecision::Enter)
    }

    pub fn should_quote_normal(&self) -> bool {
        matches!(self, SignalDecision::Enter | SignalDecision::Wait)
    }

    pub fn should_skip(&self) -> bool {
        matches!(self, SignalDecision::Skip | SignalDecision::Defensive)
    }
}