// HYPE/src/filters/kalman.rs
// A fast 1D Kalman Filter optimized for real-time market metrics.

pub struct Kalman1D {
    /// E state estimate
    pub x: f64,
    /// Estimate uncertainty / variance
    pub p: f64,
    /// Processing noise (how fast do we expect the true state to drift over time)
    pub q: f64,
    /// Measurement noise (how much do we trust the analyzer sensors)
    pub r: f64,
}

impl Kalman1D {
    pub fn new(initial_x: f64, initial_p: f64, q: f64, r: f64) -> Self {
        Self { x: initial_x, p: initial_p, q, r }
    }

    /// Step 1: Predict the next state.
    /// In our cybernetic loop, if the probe model says it's a random walk, we just increase uncertainty.
    pub fn predict(&mut self) {
        // x = x (assuming zero structural drift between ticks as the baseline)
        self.p += self.q;
    }

    /// Step 2: Update the state with a new measurement from the analyzers.
    pub fn update(&mut self, measurement: f64) {
        // Calculate Kalman Gain
        let k = self.p / (self.p + self.r);
        
        // Update estimate with measurement
        self.x += k * (measurement - self.x);
        
        // Update uncertainty
        self.p = (1.0 - k) * self.p;
    }

    /// Shortcut for predict + update in one real-time cycle
    pub fn step(&mut self, measurement: f64) -> f64 {
        self.predict();
        self.update(measurement);
        self.x
    }
}
