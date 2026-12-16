/// Minimum retention before a non-pinned node becomes eligible for archival.
pub const ARCHIVE_RETENTION_THRESHOLD: f64 = 0.25;

/// Ebbinghaus forgetting curve: `W(t) = W_0 * exp(-lambda * dt)`.
/// Here `lambda = 1.0 / strength.max(1.0)` and `W_0` defaults to `1.0`.
pub fn compute_ebbinghaus_retention(
    initial_weight: f64,
    elapsed_days: f64,
    strength: f64,
    pinned: bool,
) -> f64 {
    if pinned {
        return 1.0;
    }
    let w0 = initial_weight.clamp(0.05, 1.0);
    let safe_days = elapsed_days.max(0.0);
    let lambda = 1.0 / strength.max(1.0);
    (w0 * (-lambda * safe_days).exp()).clamp(0.05, 1.0)
}

/// Reinforces memory stability `S` on successful recall (`memory_reinforce`).
pub fn reinforce_strength(current_strength: f64, boost: f64) -> f64 {
    (current_strength + boost.max(0.5)).min(30.0)
}

/// Hebbian synapse weight update for co-activated neurons.
pub fn reinforce_synapse_weight(current_weight: f64, delta: f64) -> f64 {
    (current_weight + delta.max(0.0)).clamp(0.05, 1.0)
}

/// Gradual synapse decay during sleep consolidation.
pub fn decay_synapse_weight(current_weight: f64, decay_factor: f64) -> f64 {
    (current_weight * decay_factor.clamp(0.1, 1.0)).clamp(0.0, 1.0)
}
