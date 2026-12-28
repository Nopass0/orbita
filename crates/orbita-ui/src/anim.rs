//! Движок анимаций: кубические кривые Безье (как CSS `cubic-bezier`),
//! твины с целевым значением и пружины.
//!
//! Все анимации считаются от абсолютного времени кадра (секунды), поэтому
//! плавность не зависит от частоты кадров: при 60, 160 или 300 FPS окно
//! открывается одинаковые 420 мс, просто с большим числом промежуточных
//! состояний.

use hashbrown::HashMap;

use crate::math;

/// Кубическая кривая Безье `cubic-bezier(x1, y1, x2, y2)` с концами (0,0)–(1,1).
///
/// Решение `x(t) = progress` — методом Ньютона с откатом на бисекцию
/// (тот же алгоритм, что в браузерных движках).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier {
    cx: f32,
    bx: f32,
    ax: f32,
    cy: f32,
    by: f32,
    ay: f32,
}

impl CubicBezier {
    /// Создаёт кривую по двум контрольным точкам.
    ///
    /// ```
    /// use orbita_ui::anim::CubicBezier;
    /// let ease = CubicBezier::new(0.22, 0.8, 0.24, 1.0);
    /// assert_eq!(ease.eval(0.0), 0.0);
    /// assert!((ease.eval(1.0) - 1.0).abs() < 1e-4);
    /// assert!(ease.eval(0.5) > 0.5); // ease-out: к середине уже больше половины пути
    /// ```
    pub fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> CubicBezier {
        let cx = 3.0 * x1;
        let bx = 3.0 * (x2 - x1) - cx;
        let ax = 1.0 - cx - bx;
        let cy = 3.0 * y1;
        let by = 3.0 * (y2 - y1) - cy;
        let ay = 1.0 - cy - by;
        CubicBezier { cx, bx, ax, cy, by, ay }
    }

    /// Кривая из массива токена (`motion::EASE`).
    pub fn from_array(v: [f32; 4]) -> CubicBezier {
        CubicBezier::new(v[0], v[1], v[2], v[3])
    }

    fn sample_x(&self, t: f32) -> f32 {
        ((self.ax * t + self.bx) * t + self.cx) * t
    }

    fn sample_y(&self, t: f32) -> f32 {
        ((self.ay * t + self.by) * t + self.cy) * t
    }

    fn sample_dx(&self, t: f32) -> f32 {
        (3.0 * self.ax * t + 2.0 * self.bx) * t + self.cx
    }

    fn solve_x(&self, x: f32) -> f32 {
        // Ньютон: быстро сходится на гладких участках.
        let mut t = x;
        for _ in 0..8 {
            let err = self.sample_x(t) - x;
            if math::abs(err) < 1e-5 {
                return t;
            }
            let d = self.sample_dx(t);
            if math::abs(d) < 1e-6 {
                break;
            }
            t -= err / d;
        }
        // Бисекция: гарантированный результат.
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        t = x;
        for _ in 0..24 {
            let v = self.sample_x(t);
            if math::abs(v - x) < 1e-5 {
                break;
            }
            if x > v {
                lo = t;
            } else {
                hi = t;
            }
            t = (lo + hi) * 0.5;
        }
        t
    }

    /// Значение кривой для прогресса `x ∈ [0, 1]`.
    ///
    /// Принимает: доля прошедшего времени.
    /// Возвращает: доля пройденного пути (может слегка выходить за 0..1
    /// у «пружинящих» кривых).
    pub fn eval(&self, x: f32) -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        self.sample_y(self.solve_x(x))
    }
}

/// Кривые дизайн-системы.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ease {
    /// Линейно.
    Linear,
    /// `--ob-ease` — основное выразительное замедление.
    Out,
    /// `--ob-ease-soft` — мягкий ease-in-out для цвета.
    Soft,
    /// Damped displacement for a control that has just been released.
    /// Geometry can travel slightly past its target. Use Soft for colors.
    Settle,
}

impl Ease {
    /// Применяет кривую к прогрессу `t ∈ [0, 1]`.
    ///
    /// ```
    /// use orbita_ui::anim::Ease;
    /// assert_eq!(Ease::Linear.apply(0.25), 0.25);
    /// assert!(Ease::Out.apply(0.25) > 0.25);
    /// ```
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Ease::Linear => math::clamp(t, 0.0, 1.0),
            Ease::Out => out_curve().eval(t),
            Ease::Soft => soft_curve().eval(t),
            Ease::Settle => {
                let t = t.clamp(0., 1.);
                if t == 1. { return 1.; }
                // Step response of a damped oscillator, evaluated from elapsed
                // time rather than accumulating error between steps at 30/120 Hz.
                let a = t * 8.;
                1. - libm::expf(-a) * (libm::cosf(a) + libm::sinf(a))
            }
        }
    }
}

fn out_curve() -> CubicBezier {
    CubicBezier::new(0.22, 0.8, 0.24, 1.0)
}

fn soft_curve() -> CubicBezier {
    CubicBezier::new(0.4, 0.0, 0.2, 1.0)
}

/// Твин: значение, плавно идущее от `from` к `to` за `duration` секунд.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    /// Начальное значение текущего перехода.
    pub from: f32,
    /// Целевое значение.
    pub to: f32,
    /// Время старта перехода (сек).
    pub start: f64,
    /// Длительность (сек).
    pub duration: f32,
    /// Кривая.
    pub ease: Ease,
}

impl Tween {
    /// Неподвижное значение (без перехода).
    ///
    /// ```
    /// use orbita_ui::anim::Tween;
    /// let t = Tween::fixed(1.0);
    /// assert_eq!(t.value(100.0), 1.0);
    /// ```
    pub fn fixed(v: f32) -> Tween {
        Tween { from: v, to: v, start: 0.0, duration: 0.0, ease: Ease::Linear }
    }

    /// Значение в момент времени `now`.
    pub fn value(&self, now: f64) -> f32 {
        if self.duration <= 0.0 {
            return self.to;
        }
        let p = ((now - self.start) as f32) / self.duration;
        if p >= 1.0 {
            return self.to;
        }
        let k = self.ease.apply(math::max(p, 0.0));
        math::lerp(self.from, self.to, k)
    }

    /// Завершён ли переход к моменту `now`.
    pub fn done(&self, now: f64) -> bool {
        self.duration <= 0.0 || (now - self.start) as f32 >= self.duration
    }

    /// Запускает переход к новой цели из текущего значения (без скачков).
    ///
    /// ```
    /// use orbita_ui::anim::{Ease, Tween};
    /// let mut t = Tween::fixed(0.0);
    /// t.retarget(1.0, 0.0, 0.5, Ease::Linear);
    /// assert!((t.value(0.25) - 0.5).abs() < 1e-5);
    /// ```
    pub fn retarget(&mut self, to: f32, now: f64, duration: f32, ease: Ease) {
        if math::abs(self.to - to) < 1e-6 {
            return;
        }
        let current = self.value(now);
        *self = Tween { from: current, to, start: now, duration, ease };
    }
}

/// Критически демпфированная пружина (плавное «догоняние» цели без перелёта).
///
/// Используется для перетаскивания (окна, ползунки) и прокрутки: значение
/// следует за курсором с естественной инерцией, не зависящей от FPS.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Spring {
    /// Текущее значение.
    pub value: f32,
    /// Текущая скорость.
    pub velocity: f32,
}

impl Spring {
    /// Создаёт пружину в состоянии покоя.
    pub const fn new(value: f32) -> Spring {
        Spring { value, velocity: 0.0 }
    }

    /// Шаг симуляции.
    ///
    /// Принимает: `target` — цель, `dt` — шаг времени (сек), `omega` —
    /// жёсткость (рад/с, 20–40 — отзывчиво).
    /// Возвращает: новое значение.
    ///
    /// ```
    /// use orbita_ui::anim::Spring;
    /// let mut s = Spring::new(0.0);
    /// for _ in 0..200 { s.step(100.0, 1.0 / 160.0, 30.0); }
    /// assert!((s.value - 100.0).abs() < 0.5);
    /// ```
    pub fn step(&mut self, target: f32, dt: f32, omega: f32) -> f32 {
        // Аналитическое решение критически демпфированного осциллятора —
        // устойчиво при любом dt (в отличие от явного Эйлера).
        let dt = math::clamp(dt, 0.0, 0.1);
        let x = self.value - target;
        let e = math::exp(-omega * dt);
        let new_x = (x + (self.velocity + omega * x) * dt) * e;
        self.velocity = (self.velocity - omega * (self.velocity + omega * x) * dt) * e;
        self.value = target + new_x;
        if math::abs(new_x) < 0.01 && math::abs(self.velocity) < 0.05 {
            self.value = target;
            self.velocity = 0.0;
        }
        self.value
    }

    /// Покоится ли пружина в цели.
    pub fn settled(&self, target: f32) -> bool {
        self.value == target && self.velocity == 0.0
    }
}

/// Хранилище анимаций по ключу: каждый виджет просит «значение, идущее к
/// цели», а хранилище само помнит, откуда и когда начался переход.
#[derive(Default)]
pub struct Anims {
    tracks: HashMap<u64, Tween>,
    /// Множитель длительностей: 1 — как в дизайне, 0 — анимации выключены.
    pub speed: f32,
    tracks_active: bool,
    external_active: bool,
}

impl Anims {
    /// Пустое хранилище (анимации включены).
    pub fn new() -> Anims {
        Anims { tracks: HashMap::new(), speed: 1.0, tracks_active: false, external_active: false }
    }

    /// При выключении завершаем и скрытые переходы, к которым в этом
    /// кадре никто не обратится. Запросы перерисовки от других источников
    /// (ввод, часы) остаются в силе.
    pub(crate) fn set_speed(&mut self, speed: f32) {
        if speed == 0.0 && self.speed != 0.0 {
            for track in self.tracks.values_mut() {
                *track = Tween::fixed(track.to);
            }
            self.tracks_active = false;
        }
        self.speed = speed;
    }

    /// Значение анимации `key`, плавно идущей к `target`.
    ///
    /// Принимает: `key` — стабильный идентификатор, `target` — цель,
    /// `duration` — длительность перехода, `ease` — кривая, `now` — время кадра.
    /// Возвращает: текущее значение. При первом обращении — сразу `target`.
    ///
    /// ```
    /// use orbita_ui::anim::{Anims, Ease};
    /// let mut a = Anims::new();
    /// assert_eq!(a.to(1, 0.0, 0.2, Ease::Linear, 0.0), 0.0);
    /// a.to(1, 1.0, 0.2, Ease::Linear, 1.0); // старт перехода
    /// let mid = a.to(1, 1.0, 0.2, Ease::Linear, 1.1);
    /// assert!((mid - 0.5).abs() < 1e-4);
    /// ```
    pub fn to(&mut self, key: u64, target: f32, duration: f32, ease: Ease, now: f64) -> f32 {
        let dur = duration * self.speed;
        let tr = self.tracks.entry(key).or_insert_with(|| Tween::fixed(target));
        // Turning motion off must also settle an already running transition
        // whose target did not change.
        if dur <= 0.0 {
            *tr = Tween::fixed(target);
            return target;
        }
        // Hover, focus, visibility and window progress use a unit interval.
        // A reversal should traverse only the distance already covered. A
        // short easing tail keeps rapid direction changes continuous.
        let dur = if (target == 0. || target == 1.) && target != tr.to && !tr.done(now)
            && (0.0..=1.0).contains(&tr.from) && (0.0..=1.0).contains(&tr.to)
        {
            dur * math::abs(tr.value(now) - target).max(0.2)
        } else { dur };
        tr.retarget(target, now, dur, ease);
        if !tr.done(now) {
            self.tracks_active = true;
        }
        tr.value(now)
    }

    /// Начать анимацию «с нуля»: значение мгновенно ставится в `from`
    /// и идёт к `to` (для появлений: окно, меню, тост).
    pub fn start(&mut self, key: u64, from: f32, to: f32, duration: f32, ease: Ease, now: f64) {
        let duration = duration * self.speed;
        self.tracks.insert(
            key,
            Tween { from, to, start: now, duration, ease },
        );
        self.tracks_active |= duration > 0.0 && from != to;
    }

    /// Текущее значение без изменения цели (`None`, если ключа нет).
    pub fn get(&self, key: u64, now: f64) -> Option<f32> {
        self.tracks.get(&key).map(|t| if self.speed <= 0. { t.to } else { t.value(now) })
    }

    /// Завершён ли переход ключа (отсутствующий считается завершённым).
    pub fn finished(&self, key: u64, now: f64) -> bool {
        self.speed <= 0. || self.tracks.get(&key).map(|t| t.done(now)).unwrap_or(true)
    }

    /// Удаляет анимацию.
    pub fn remove(&mut self, key: u64) {
        self.tracks.remove(&key);
    }

    /// Были ли незавершённые переходы в этом кадре (нужен ли следующий кадр).
    ///
    /// Сбрасывает флаг — вызывается один раз в конце кадра.
    pub fn take_active(&mut self) -> bool {
        let active = self.active();
        self.tracks_active = false;
        self.external_active = false;
        active
    }

    // Work can arrive between the compositor taking the last frame's flag
    // and its next poll. Inspect it without consuming the request.
    pub(crate) fn active(&self) -> bool {
        self.tracks_active || self.external_active
    }

    /// Отмечает, что в кадре идёт анимация, которой нет в хранилище
    /// (пружины, мигание курсора).
    pub fn mark_active(&mut self) {
        self.external_active = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_is_monotonic_for_design_curves() {
        for curve in [out_curve(), soft_curve()] {
            let mut prev = 0.0;
            for i in 0..=100 {
                let v = curve.eval(i as f32 / 100.0);
                assert!(v + 1e-4 >= prev, "curve must not go backwards");
                prev = v;
            }
            assert!((prev - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn tween_retarget_keeps_continuity() {
        let mut t = Tween::fixed(0.0);
        t.retarget(10.0, 0.0, 1.0, Ease::Linear);
        let at = t.value(0.5);
        t.retarget(0.0, 0.5, 1.0, Ease::Linear);
        assert!((t.value(0.5) - at).abs() < 1e-4);
    }

    #[test]
    fn anims_speed_zero_is_instant() {
        let mut a = Anims::new();
        a.speed = 0.0;
        a.to(7, 0.0, 1.0, Ease::Out, 0.0);
        assert_eq!(a.to(7, 1.0, 1.0, Ease::Out, 0.01), 1.0);
    }

    #[test]
    fn disabling_tracks_preserves_independent_redraw_requests() {
        let mut a = Anims::new();
        for external in [false, true] {
            a.set_speed(1.);
            a.start(1, 0., 1., 1., Ease::Linear, 0.);
            if external {
                a.mark_active();
            }
            a.set_speed(0.);
            assert_eq!(a.active(), external);
            assert_eq!(a.take_active(), external);
            assert!(!a.take_active());
            a.start(2, 1., 0., 1., Ease::Linear, 0.);
            a.set_speed(0.7);
            assert_eq!(a.get(1, 0.1), Some(1.));
            assert_eq!(a.get(2, 0.1), Some(0.));
            assert!(!a.take_active());
        }
    }

    #[test]
    fn partially_completed_hover_reverses_without_a_full_duration_tail() {
        let mut a = Anims::new();
        a.start(1, 0., 1., 1., Ease::Linear, 0.);
        assert_eq!(a.to(1, 0., 1., Ease::Linear, 0.25), 0.25);
        assert_eq!(a.to(1, 0., 1., Ease::Linear, 0.375), 0.125);
        assert!(a.finished(1, 0.5));
        a.start(2, 0., 1., 1., Ease::Soft, 1.);
        a.speed = 0.;
        assert_eq!(a.get(2, 1.01), Some(1.));
        assert!(a.finished(2, 1.01));
        assert_eq!(a.to(2, 1., 1., Ease::Soft, 1.01), 1.);
        a.speed = 1.;
        assert_eq!(a.get(2, 1.02), Some(1.));
    }
}


/// Input bypasses the animation budget. Idle frames still advance the clock,
/// cursor blink and external state without rebuilding the scene on every poll.
#[derive(Default)]
pub struct FramePacer {
    last: Option<f64>,
    active_until: f64,
    last_keyboard: Option<f64>,
}

impl FramePacer {
    /// Drain at most 64 keyboard bytes per turn. An empty controller needs
    /// at most 4,000 status port reads per second, even if the application
    /// and compositor queues are polled more often. A full batch requests
    /// an immediate follow-up. Return true if any scan code was consumed.
    pub fn poll_keyboard(&mut self, now: f64, mut read: impl FnMut() -> bool) -> bool {
        if let Some(last) = self.last_keyboard
            && now >= last && now - last < 0.00025
        {
            return false;
        }
        for i in 0..64 {
            if !read() {
                self.last_keyboard = (now.is_finite() && now > 0.).then_some(now);
                return i != 0;
            }
        }
        self.last_keyboard = None;
        true
    }

    /// Background projections can start after the recent-input cadence
    /// settles. Real input always bypasses this gate and the animation timer.
    pub fn quiet(&self, now: f64) -> bool {
        now >= self.active_until
    }

    /// Render once on the next poll when a change arrived during recording.
    /// This does not invent input, alter keyboard polling or extend the
    /// high-frequency animation period.
    pub fn invalidate(&mut self) {
        self.last = None;
    }

    /// Decide whether to compose at monotonic time in seconds.
    pub fn due(&mut self, now: f64, input: bool, animating: bool) -> bool {
        self.due_at(now, input, animating, 60)
    }

    /// Choose the active animation cadence without throttling input or idle sleep.
    pub fn due_at(&mut self, now: f64, input: bool, animating: bool, hz: u8) -> bool {
        self.due_at_with_idle(now, input, animating, hz, false)
    }

    /// A static launch screen may refresh once a second to keep the clock
    /// moving. Recheck `slow_idle` on every poll. Input, recent interaction,
    /// animation and [invalidation](Self::invalidate) keep their usual timing.
    pub fn due_at_with_idle(&mut self, now: f64, input: bool, animating: bool, hz: u8, slow_idle: bool) -> bool {
        // A VM resume, clock-source switch, or a malformed host timestamp can
        // briefly move the reported time backwards or produce NaN. Treat the
        // pacer's clock as monotonic so an invalid sample cannot extend an
        // animation, make the idle timer negative, or poison all later polls.
        let now = match self.last {
            Some(last) if !now.is_finite() || now < last => last,
            _ if now.is_finite() => now,
            _ => 0.0,
        };
        if input { self.active_until = now + 0.3; }
        let period = if animating || now < self.active_until {
            1.0 / f64::from(hz.clamp(30, 120))
        } else if slow_idle {
            1.0
        } else {
            0.125
        };
        if !input && let Some(last) = self.last && now >= last {
            if now - last < period { return false; }
            // Preserve the cadence after a slightly late wakeup. Once a
            // whole frame was missed, skip it instead of issuing a burst.
            if animating && now - last < 1.5 * period {
                self.last = Some(last + period);
                return true;
            }
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod pacing_tests {
    use super::FramePacer;

    #[test]
    fn static_wait_keeps_a_one_second_clock_and_exits_without_a_latched_deadline() {
        let mut p = FramePacer::default();
        assert!(p.due_at_with_idle(1., false, false, 60, true));
        for i in 1..8 {
            assert!(!p.due_at_with_idle(1. + f64::from(i) / 8., false, false, 60, true));
        }
        assert!(!p.due_at_with_idle(f64::NAN, false, false, 60, true));
        assert!(!p.due_at_with_idle(0., false, false, 60, true));
        assert!(p.due_at_with_idle(2., false, false, 60, true));
        assert!(!p.due_at_with_idle(2.125, false, false, 60, true));
        assert!(p.due_at_with_idle(2.125, false, false, 60, false));
        assert!(p.due_at(2.25, false, false, 60));
    }

    #[test]
    fn static_wait_yields_to_damage_motion_and_recent_input() {
        let mut p = FramePacer::default();
        assert!(p.due_at_with_idle(1., false, false, 60, true));
        p.invalidate();
        assert!(p.due_at_with_idle(1.001, false, false, 60, true));
        assert!(p.quiet(1.001));
        assert!(!p.due_at_with_idle(1.021, false, true, 30, true));
        assert!(p.due_at_with_idle(1.021, false, true, 60, true));
        assert!(p.due_at_with_idle(1.022, true, false, 60, true));
        assert!(p.due_at_with_idle(1.042, false, false, 60, true));
        assert!(!p.due_at_with_idle(1.4, false, false, 60, true));
        assert!(p.due_at_with_idle(1.401, true, false, 60, true));
    }

    #[test]
    fn configured_rate_limits_motion_but_never_delays_input() {
        let mut clock = FramePacer::default();
        assert!(clock.due_at(1.0, false, true, 30));
        assert!(!clock.due_at(1.02, false, true, 30));
        assert!(clock.due_at(1.02, false, true, 120));
        assert!(clock.due_at(1.021, true, true, 30));
    }

    #[test]
    fn changes_during_recording_skip_one_wait_and_preserve_idle_cadence() {
        let mut p = FramePacer::default();
        assert!(p.due(1., true, false));
        assert!(!p.due(1.001, false, true));
        p.invalidate();
        assert!(p.due(1.001, false, true));
        assert!(!p.due(1.002, false, true));
        assert!(p.quiet(1.31));
        p.invalidate();
        assert!(p.due(1.31, false, false));
        assert!(p.quiet(1.31));
        assert!(!p.due(1.4, false, false));
        assert!(p.due(1.44, false, false));
    }

    #[test]
    fn progress_labels_update_immediately_without_restarting_input_cadence() {
        let mut clock = FramePacer::default();
        assert!(clock.due_at(0.0, true, false, 60));
        for second in 1..=4 {
            let at = f64::from(second);
            clock.invalidate();
            assert!(clock.due_at(at, false, false, 60));
            assert!(clock.quiet(at));
            assert!(!clock.due_at(at + 0.02, false, false, 60));
            assert!(clock.due_at(at + 0.125, false, false, 60));
        }
        assert!(clock.due_at(4.126, true, false, 60));
        assert!(!clock.quiet(4.14));
        assert!(clock.due_at(4.146, false, false, 60));
    }

    #[test]
    fn idle_keyboard_polling_is_bounded_and_a_backlog_never_waits() {
        let mut p = FramePacer::default();
        let mut polls = 0;
        for i in 0..1000 {
            assert!(!p.poll_keyboard(1. + i as f64 / 1_000_000., || { polls += 1; false }));
        }
        assert_eq!(polls, 4);
        let mut waiting = 67;
        let mut read = || {
            if waiting == 0 { return false; }
            waiting -= 1;
            true
        };
        assert!(p.poll_keyboard(1.1, &mut read));
        assert!(p.poll_keyboard(1.1, &mut read));
        assert_eq!(waiting, 0);
        assert!(!p.poll_keyboard(1.10001, || panic!("empty batch was polled early")));
        for now in [0.9, 0., 0., f64::NAN, 0.9] {
            let mut called = false;
            assert!(!p.poll_keyboard(now, || { called = true; false }));
            assert!(called);
        }
    }

    #[test]
    fn only_speculative_work_waits_for_a_quiet_desktop() {
        let mut clock = FramePacer::default();
        for n in 0..180 {
            let now = 1. + n as f64 / 180.;
            assert!(clock.due(now, true, true));
            assert!(!clock.quiet(now));
        }
        assert!(!clock.quiet(2.29));
        assert!(clock.quiet(2.31));
        assert!(clock.due(2.31, true, false));
        assert!(!clock.quiet(2.32));
    }

    #[test]
    fn animation_keeps_cadence_after_jitter_but_skips_missed_frames() {
        let mut p = FramePacer::default();
        assert!(p.due(0., false, true));
        assert!(p.due(0.021, false, true));
        assert!(p.due(0.034, false, true));
        assert!(p.due(1.01, false, true));
        assert!(!p.due(1.011, false, true));
        assert!(p.due(1.012, true, true));
    }

    #[test]
    fn idle_frames_skip_work_but_input_and_animation_do_not_wait_for_heartbeat() {
        let mut clock = FramePacer::default();
        assert!(clock.due(1.0, false, false));
        assert!(!clock.due(1.1, false, false));
        assert!(clock.due(1.101, true, false));
        assert!(!clock.due(1.11, false, true));
        assert!(clock.due(1.12, false, true));
        assert!(clock.due(2.0, false, false));
        assert!(!clock.due(2.05, false, false));
        assert!(clock.due(2.06, false, true));
    }

    #[test]
    fn clock_regressions_and_nan_keep_the_pacer_monotonic() {
        let mut clock = FramePacer::default();
        assert!(clock.due_at(10.0, true, true, 60));
        assert!(!clock.due_at(9.0, false, true, 60));
        assert!(!clock.due_at(f64::NAN, false, true, 60));
        assert!(clock.due_at(10.02, false, true, 60));
        assert!(clock.quiet(10.31));
    }
}
