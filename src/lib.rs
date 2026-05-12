use wasm_bindgen::prelude::*;

// =========================
// 개념 정리 (Rust → WASM)
// =========================
// - WebAssembly(WASM)는 "브라우저가 실행할 수 있는 바이너리 포맷"입니다.
// - Rust 코드를 WASM으로 컴파일한 뒤, JS에서 호출하려면 "경계(ABI)"를 만들어야 합니다.
// - `wasm-bindgen`은 Rust↔JS 사이의 타입/호출 규약을 자동으로 생성해주는 도구입니다.
//
// 이 파일의 목표:
// - JS가 `new AntEngine()`처럼 편하게 쓸 수 있는 최소 엔진 API를 제공
// - 입력이 이상해도( NaN/Infinity/음수 등 ) 엔진이 죽지 않게 방어
//
// 주의:
// - `crates/ant-engine-wasm/pkg/*`는 `wasm-pack build`가 자동 생성합니다.
//   따라서 "설명 주석"은 원본 소스(여기)에 두는 게 유지보수에 유리합니다.

#[wasm_bindgen]
pub struct AntEngine {
    // Option을 쓰는 이유:
    // - 첫 이벤트 시점에는 "이전 이벤트"가 존재하지 않습니다.
    // - 0.0 같은 센티넬 값으로 구분하면 의미가 섞이기 쉬워서 `Option`으로 상태를 분리합니다.
    last_event_time_ms: Option<f64>,
    // Vec을 쓰는 이유:
    // - 이벤트 간격(Δt)을 시간 순서대로 누적합니다.
    // - MVP에서는 원시 궤적(x,y) 대신 간격만으로도 "규칙성"을 관찰할 수 있습니다.
    event_intervals_ms: Vec<f64>,

    // 마우스 궤적(최근 N개) 저장
    // - (x, y, t)로부터 속도/가속도/곡률/지터 같은 특징량을 계산합니다.
    mouse_points: Vec<MousePoint>,

    // 클릭 포인트(최근 N개) 저장
    click_points: Vec<MousePoint>,
}

#[derive(Clone, Copy)]
struct MousePoint {
    x: f64,
    y: f64,
    t_ms: f64,
}

#[wasm_bindgen]
impl AntEngine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> AntEngine {
        AntEngine {
            last_event_time_ms: None,
            event_intervals_ms: Vec::new(),
            mouse_points: Vec::new(),
            click_points: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.last_event_time_ms = None;
        // Vec::clear()는 "길이"만 0으로 만들고, capacity는 유지합니다.
        // - 반복 실험(리셋 후 재측정)에서 재할당 비용을 줄이는 데 유리합니다.
        self.event_intervals_ms.clear();
        self.mouse_points.clear();
        self.click_points.clear();
    }

    /// `performance.now()` (밀리초) 기준으로 이벤트 간격을 기록합니다.
    pub fn record_event_ms(&mut self, now_ms: f64) {
        // 방어적 프로그래밍:
        // - JS에서 잘못된 값(NaN/Infinity 등)이 들어와도 WASM이 패닉으로 죽지 않게 합니다.
        if !now_ms.is_finite() || now_ms < 0.0 {
            return;
        }

        if let Some(prev_ms) = self.last_event_time_ms {
            let delta_ms = now_ms - prev_ms;
            // delta_ms가 음수면(시간 역행) 데이터가 깨진 것이고,
            // 너무 크면(탭 방치 후 재개 등) 통계를 오염시키기 쉬워 MVP에서는 버립니다.
            if delta_ms.is_finite() && delta_ms >= 0.0 && delta_ms <= 60_000.0 {
                self.event_intervals_ms.push(delta_ms);
            }
        }

        self.last_event_time_ms = Some(now_ms);
    }

    /// 마우스 좌표(x,y)와 시간(t_ms)을 기록합니다.
    /// - JS에서 mousemove/pointermove 이벤트로 들어오는 좌표를 그대로 전달합니다.
    /// - t_ms는 `performance.now()` 기반(ms)을 권장합니다.
    pub fn record_mouse_point(&mut self, x: f64, y: f64, t_ms: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if !t_ms.is_finite() || t_ms < 0.0 {
            return;
        }

        // 너무 많은 샘플을 무한정 쌓지 않도록 최근 것만 유지합니다.
        const MAX_POINTS: usize = 256;
        if self.mouse_points.len() >= MAX_POINTS {
            // 앞에서부터 잘라내면 O(n)이라, MVP에서는 간단히 절반을 제거합니다.
            // (추후 ring buffer로 최적화 가능)
            let keep_from = self.mouse_points.len() / 2;
            self.mouse_points.drain(0..keep_from);
        }

        // 시간 역행/동일 타임스탬프가 과도하게 들어오면 특징량 계산이 깨질 수 있어 필터링
        if let Some(last) = self.mouse_points.last() {
            let dt = t_ms - last.t_ms;
            if !dt.is_finite() || dt < 0.0 {
                return;
            }
        }

        self.mouse_points.push(MousePoint { x, y, t_ms });
    }

    /// 클릭(또는 mousedown) 좌표를 기록합니다.
    /// - “같은 좌표를 반복 클릭” 같은 패턴은 봇에서 자주 나타나므로 별도 트랙으로 추적합니다.
    pub fn record_click_point(&mut self, x: f64, y: f64, t_ms: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        if !t_ms.is_finite() || t_ms < 0.0 {
            return;
        }

        const MAX_CLICKS: usize = 64;
        if self.click_points.len() >= MAX_CLICKS {
            let keep_from = self.click_points.len() / 2;
            self.click_points.drain(0..keep_from);
        }

        self.click_points.push(MousePoint { x, y, t_ms });
    }

    pub fn click_point_count(&self) -> usize {
        self.click_points.len()
    }

    /// 최근 클릭 좌표의 “유니크 비율”(0~1).
    /// - 값이 매우 낮으면(거의 같은 좌표만) 자동화 가능성이 큼
    pub fn click_unique_ratio(&self) -> f64 {
        click_unique_ratio(&self.click_points).unwrap_or(0.0)
    }

    /// 최근 궤적 구간이 “반복되는 정도”(0~1).
    /// - 동일 패턴을 반복 재생하면 값이 커집니다.
    pub fn mouse_repeat_ratio(&self) -> f64 {
        mouse_repeat_ratio(&self.mouse_points).unwrap_or(0.0)
    }

    pub fn mouse_point_count(&self) -> usize {
        self.mouse_points.len()
    }

    /// 경로 길이 / 시작-끝 직선거리 비율 (tortuosity, 1에 가까울수록 직선에 가까움)
    pub fn mouse_tortuosity(&self) -> f64 {
        mouse_tortuosity(&self.mouse_points).unwrap_or(0.0)
    }

    /// 평균 회전 각도(라디안). 값이 클수록 방향 전환이 많음(곡률/지터와 연관)
    pub fn mouse_mean_turn_angle_rad(&self) -> f64 {
        mouse_mean_turn_angle_rad(&self.mouse_points).unwrap_or(0.0)
    }

    /// 속도 변동계수(CV = std/mean). 규칙적(기계적)일수록 낮아지는 경향
    pub fn mouse_speed_cv(&self) -> f64 {
        mouse_speed_cv(&self.mouse_points).unwrap_or(0.0)
    }

    /// 미세 지터 점수(0~1 근사): 방향 부호 변화가 많을수록 증가
    pub fn mouse_jitter_score(&self) -> f64 {
        mouse_jitter_score(&self.mouse_points).unwrap_or(0.0)
    }

    pub fn interval_count(&self) -> usize {
        self.event_intervals_ms.len()
    }

    pub fn mean_interval_ms(&self) -> f64 {
        mean(&self.event_intervals_ms).unwrap_or(0.0)
    }

    pub fn stddev_interval_ms(&self) -> f64 {
        stddev(&self.event_intervals_ms).unwrap_or(0.0)
    }

    /// MVP 휴리스틱
    /// - 표본이 너무 적으면 판정 보류(=false)
    /// - 지나치게 규칙적인 간격(표준편차가 매우 작음)은 매크로 가능성이 높음
    pub fn is_human_mvp(&self) -> bool {
        // 표본 수가 적으면 분산/표준편차가 안정적으로 나오지 않아서 "보류"합니다.
        if self.event_intervals_ms.len() < 12 {
            return false;
        }

        let mean_ms = match mean(&self.event_intervals_ms) {
            Some(v) if v.is_finite() && v > 0.0 => v,
            _ => return false,
        };

        let std_ms = match stddev(&self.event_intervals_ms) {
            Some(v) if v.is_finite() && v >= 0.0 => v,
            _ => return false,
        };

        // 너무 빠른 입력만 지속되는 경우(예: 자동화) 방어
        // - 이 수치는 "정답"이 아니라 MVP에서 확인하기 위한 가드레일입니다.
        if mean_ms < 8.0 {
            return false;
        }

        // 변동계수(CV) 기반: std/mean
        // - CV는 단위가 사라져서(정규화) 평균 크기와 무관하게 "규칙성"을 볼 수 있습니다.
        // - std가 작고 mean이 일정하면 CV가 매우 작아집니다 → 기계적 규칙성 의심
        let cv = std_ms / mean_ms;

        // 매우 규칙적이면(낮은 CV) 봇으로 의심
        let timing_ok = cv >= 0.06;

        // --- 궤적 기반(추가 방어 레이어) ---
        // 원칙:
        // - (x,y,t) 데이터가 충분히 쌓였을 때만 추가 지표를 참고합니다.
        // - 이 값들은 "정답"이 아니라, 매크로가 간단히 타이밍만 흔들어서 통과하는 것을 막기 위한 2차 필터입니다.
        let motion_ok = if self.mouse_points.len() >= 24 {
            let tort = mouse_tortuosity(&self.mouse_points).unwrap_or(0.0);
            let turn = mouse_mean_turn_angle_rad(&self.mouse_points).unwrap_or(0.0);
            let speed_cv = mouse_speed_cv(&self.mouse_points).unwrap_or(0.0);
            let jitter = mouse_jitter_score(&self.mouse_points).unwrap_or(0.0);
            let repeat_ratio = mouse_repeat_ratio(&self.mouse_points).unwrap_or(0.0);

            // 해석(대략적인 방향성):
            // - tortuosity가 1.0에 너무 가깝고(turn, jitter도 너무 낮음) 속도 CV도 극저면 "너무 완벽한 직선/등속"일 수 있음
            // - 반대로 turn/jitter가 약간 존재하고 speed_cv가 어느 정도 있으면 인간 입력 가능성이 상승
            let not_too_perfect = !(tort > 1.02 && turn < 0.02 && jitter < 0.02 && speed_cv < 0.04);
            // 동일 궤적이 계속 재생되는 경우(반복 비율이 높음)도 봇 의심
            let not_repeating = repeat_ratio < 0.55;

            not_too_perfect && not_repeating
        } else {
            true
        };

        // --- 클릭 패턴 기반(추가 방어 레이어) ---
        // “같은 지점만 반복 클릭”은 자동화에서 매우 흔합니다.
        let click_ok = if self.click_points.len() >= 8 {
            let unique_ratio = click_unique_ratio(&self.click_points).unwrap_or(1.0);
            // 유니크가 극저면(거의 한 점) 의심
            unique_ratio >= 0.20
        } else {
            true
        };

        timing_ok && motion_ok && click_ok
    }
}

fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sum = 0.0;
    let mut count = 0usize;
    for &v in values {
        if v.is_finite() {
            sum += v;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    Some(sum / (count as f64))
}

fn stddev(values: &[f64]) -> Option<f64> {
    let m = mean(values)?;
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    for &v in values {
        if v.is_finite() {
            let d = v - m;
            sum_sq += d * d;
            count += 1;
        }
    }
    if count < 2 {
        return None;
    }
    Some((sum_sq / ((count - 1) as f64)).sqrt())
}

fn mouse_tortuosity(points: &[MousePoint]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let start = points.first()?;
    let end = points.last()?;

    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let displacement = (dx * dx + dy * dy).sqrt();
    if !displacement.is_finite() || displacement <= 0.0 {
        return None;
    }

    let mut path_len = 0.0;
    for w in points.windows(2) {
        let a = w[0];
        let b = w[1];
        let ddx = b.x - a.x;
        let ddy = b.y - a.y;
        let d = (ddx * ddx + ddy * ddy).sqrt();
        if d.is_finite() {
            path_len += d;
        }
    }
    if !path_len.is_finite() || path_len <= 0.0 {
        return None;
    }
    Some(path_len / displacement)
}

fn mouse_mean_turn_angle_rad(points: &[MousePoint]) -> Option<f64> {
    if points.len() < 3 {
        return None;
    }

    let mut sum = 0.0;
    let mut count = 0usize;

    for w in points.windows(3) {
        let p0 = w[0];
        let p1 = w[1];
        let p2 = w[2];

        let v1x = p1.x - p0.x;
        let v1y = p1.y - p0.y;
        let v2x = p2.x - p1.x;
        let v2y = p2.y - p1.y;

        let n1 = (v1x * v1x + v1y * v1y).sqrt();
        let n2 = (v2x * v2x + v2y * v2y).sqrt();
        if !(n1.is_finite() && n2.is_finite()) || n1 == 0.0 || n2 == 0.0 {
            continue;
        }

        let dot = v1x * v2x + v1y * v2y;
        let cos = (dot / (n1 * n2)).clamp(-1.0, 1.0);
        let angle = cos.acos(); // [0..pi]
        if angle.is_finite() {
            sum += angle;
            count += 1;
        }
    }

    if count == 0 {
        return None;
    }
    Some(sum / (count as f64))
}

fn mouse_speed_cv(points: &[MousePoint]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }

    let mut speeds = Vec::with_capacity(points.len().saturating_sub(1));
    for w in points.windows(2) {
        let a = w[0];
        let b = w[1];
        let dt = b.t_ms - a.t_ms;
        if !dt.is_finite() || dt <= 0.0 || dt > 1_000.0 {
            continue;
        }
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let dist = (dx * dx + dy * dy).sqrt();
        if !dist.is_finite() {
            continue;
        }
        let speed = dist / dt; // px per ms
        if speed.is_finite() && speed >= 0.0 {
            speeds.push(speed);
        }
    }

    let m = mean(&speeds)?;
    if m <= 0.0 {
        return None;
    }
    let s = stddev(&speeds)?;
    Some(s / m)
}

fn mouse_jitter_score(points: &[MousePoint]) -> Option<f64> {
    if points.len() < 4 {
        return None;
    }

    // 단순 근사:
    // - 연속 구간에서 dx, dy의 부호 변화가 잦으면 미세 떨림/방향 흔들림이 있다고 봅니다.
    let mut sign_changes = 0usize;
    let mut steps = 0usize;

    let mut prev_dx_sign: i8 = 0;
    let mut prev_dy_sign: i8 = 0;

    for w in points.windows(2) {
        let a = w[0];
        let b = w[1];
        let dx = b.x - a.x;
        let dy = b.y - a.y;

        if !dx.is_finite() || !dy.is_finite() {
            continue;
        }

        let dx_sign = if dx > 0.0 { 1 } else if dx < 0.0 { -1 } else { 0 };
        let dy_sign = if dy > 0.0 { 1 } else if dy < 0.0 { -1 } else { 0 };

        if steps > 0 {
            if prev_dx_sign != 0 && dx_sign != 0 && prev_dx_sign != dx_sign {
                sign_changes += 1;
            }
            if prev_dy_sign != 0 && dy_sign != 0 && prev_dy_sign != dy_sign {
                sign_changes += 1;
            }
        }

        prev_dx_sign = dx_sign;
        prev_dy_sign = dy_sign;
        steps += 1;
    }

    if steps < 3 {
        return None;
    }

    // 0~1 근사 정규화(대충): 변화 수가 많을수록 1에 가까워지게
    let denom = (steps.saturating_sub(1) * 2).max(1) as f64;
    Some((sign_changes as f64 / denom).clamp(0.0, 1.0))
}

fn quantize_i32(v: f64, step: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    (v / step).round() as i32
}

fn fnv1a64_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn mouse_segment_signature(points: &[MousePoint]) -> Option<u64> {
    // 마지막 32포인트 구간을 “상대 델타”로 요약합니다.
    // - 절대 좌표가 아니라 상대 변화를 쓰면, 화면 위치가 달라도 같은 패턴 반복을 잡기 쉽습니다.
    const SEG: usize = 32;
    if points.len() < SEG {
        return None;
    }
    let slice = &points[points.len() - SEG..];

    let base = slice.first()?;
    let mut buf: Vec<u8> = Vec::with_capacity(SEG * 12);

    let mut last = *base;
    for &p in slice.iter().skip(1) {
        // 위치는 1px 단위, 시간은 4ms 단위로 양자화(노이즈에 조금 둔감하게)
        let dx = quantize_i32(p.x - last.x, 1.0);
        let dy = quantize_i32(p.y - last.y, 1.0);
        let dt = quantize_i32(p.t_ms - last.t_ms, 4.0);

        buf.extend_from_slice(&dx.to_le_bytes());
        buf.extend_from_slice(&dy.to_le_bytes());
        buf.extend_from_slice(&dt.to_le_bytes());

        last = p;
    }

    // base는 사실상 사용하지 않지만, 컴파일러 경고 회피 및 의미 유지
    let _ = base;
    Some(fnv1a64_hash(&buf))
}

fn mouse_repeat_ratio(points: &[MousePoint]) -> Option<f64> {
    // 최근 구간 시그니처가 반복 등장하는 비율을 근사합니다.
    // - 동일 매크로 동작을 “리플레이”하면 시그니처가 자주 재등장합니다.
    if points.len() < 64 {
        return None;
    }

    // 최근 6개 구간 시그니처를 생성하여, 중복이 얼마나 되는지 측정
    let mut sigs: Vec<u64> = Vec::new();
    let mut end = points.len();
    for _ in 0..6 {
        if end < 32 {
            break;
        }
        let s = mouse_segment_signature(&points[..end])?;
        sigs.push(s);
        // 구간을 겹치게 잡되(16포인트 슬라이드), 반복 검출 민감도를 올림
        end = end.saturating_sub(16);
    }

    if sigs.len() < 4 {
        return None;
    }

    let total = sigs.len();
    let mut unique = 0usize;
    for i in 0..sigs.len() {
        if !sigs[..i].contains(&sigs[i]) {
            unique += 1;
        }
    }
    let dup = total.saturating_sub(unique);
    Some((dup as f64 / (total as f64)).clamp(0.0, 1.0))
}

fn click_unique_ratio(points: &[MousePoint]) -> Option<f64> {
    if points.is_empty() {
        return None;
    }

    // 2px 격자로 양자화해서 “사실상 같은 위치”를 하나로 봅니다.
    let mut uniques: Vec<(i32, i32)> = Vec::new();
    for &p in points {
        let qx = quantize_i32(p.x, 2.0);
        let qy = quantize_i32(p.y, 2.0);
        if !uniques.contains(&(qx, qy)) {
            uniques.push((qx, qy));
        }
    }

    Some((uniques.len() as f64 / points.len() as f64).clamp(0.0, 1.0))
}
