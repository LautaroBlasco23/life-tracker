//! Prometheus metrics, mirroring
//! `backend/internal/infrastructure/monitoring/prometheus_metrics.go`.
//!
//! The Go backend uses the process-global default registry (which also exposes
//! `go_*` collector metrics). The Rust foundation uses an explicit [`Registry`]
//! per [`AppMetrics`] so unit tests can build independent servers. Metric
//! names, types, help strings, label sets, label values, units and histogram
//! buckets are identical to Go for every ported collector. The Go collectors
//! that no domain ever touches (time-record and database query metrics, see
//! the report) are intentionally not defined here.

use std::sync::Arc;

use prometheus::{
    Counter, CounterVec, Gauge, GaugeVec, Histogram, HistogramOpts, HistogramVec, Opts, Registry,
    TextEncoder, core::Collector, proto::MetricFamily,
};
use tracing::error;

/// HTTP metric names, kept as constants so domain agents can reuse them in
/// documentation/tests.
pub const HTTP_REQUEST_DURATION_SECONDS: &str = "lifetracker_http_request_duration_seconds";
pub const HTTP_REQUESTS_TOTAL: &str = "lifetracker_http_requests_total";
pub const HTTP_ERRORS_TOTAL: &str = "lifetracker_http_errors_total";

/// Metrics registry plus the HTTP and domain collectors.
///
/// Collectors are private; domain services record their metrics through the
/// `record_*` methods so label values stay in one place and match Go exactly.
pub struct AppMetrics {
    registry: Registry,

    // HTTP
    http_request_duration: HistogramVec,
    http_requests_total: CounterVec,
    http_errors_total: CounterVec,

    // User & auth
    user_registrations: Counter,
    active_users: Gauge,
    auth_attempts: CounterVec,
    password_changes: Counter,
    email_changes: Counter,
    token_refreshes: Counter,
    profile_image_uploads: Counter,
    profile_image_deletes: Counter,

    // Activity
    activities_created: CounterVec,
    activities_deleted: Counter,
    activities_updated: Counter,
    activity_completions: CounterVec,
    activity_completion_reverts: Counter,
    activity_streak_days: Histogram,
    active_activities: Gauge,
    activities_by_frequency: GaugeVec,
    activities_by_day_time: GaugeVec,

    // Finance
    transactions_created: CounterVec,
    transaction_amount: HistogramVec,
    transactions_deleted: Counter,
    transactions_updated: Counter,
    payments_created: CounterVec,
    payments_deleted: Counter,
    payment_amount: HistogramVec,
    fixed_transactions_total: GaugeVec,
    total_income_amount: Gauge,
    total_outcome_amount: Gauge,

    // Notes
    notes_created: Counter,
    notes_deleted: Counter,
    notes_updated: Counter,
    active_notes: Gauge,
    note_content_length: Histogram,
    note_image_uploads: Counter,

    // Sticky notes
    sticky_notes_created: Counter,
    sticky_notes_updated: Counter,
    sticky_notes_deleted: Counter,
    active_sticky_notes: Gauge,
}

impl AppMetrics {
    /// Create a fresh registry with every collector registered.
    ///
    /// Panics only on programmer error (duplicate registration inside one
    /// registry), never on external input.
    pub fn new() -> Arc<Self> {
        let registry = Registry::new();

        // --- HTTP ---------------------------------------------------------
        let http_request_duration = HistogramVec::new(
            HistogramOpts::new(
                HTTP_REQUEST_DURATION_SECONDS,
                "HTTP request duration in seconds",
            )
            .buckets(prometheus::DEFAULT_BUCKETS.to_vec()),
            &["method", "endpoint", "status"],
        )
        .expect("valid http duration metric");

        let http_requests_total = CounterVec::new(
            Opts::new(
                HTTP_REQUESTS_TOTAL,
                "Total HTTP requests by method, endpoint and status",
            ),
            &["method", "endpoint", "status"],
        )
        .expect("valid http requests metric");

        let http_errors_total = CounterVec::new(
            Opts::new(
                HTTP_ERRORS_TOTAL,
                "Total HTTP errors by method and endpoint",
            ),
            &["method", "endpoint"],
        )
        .expect("valid http errors metric");

        // --- User & auth --------------------------------------------------
        let user_registrations = counter(
            "lifetracker_user_registrations_total",
            "Total number of user registrations",
        );
        let active_users = gauge("lifetracker_active_users", "Current number of active users");
        let auth_attempts = counter_vec(
            "lifetracker_auth_attempts_total",
            "Total authentication attempts by result",
            &["result"],
        );
        let password_changes = counter(
            "lifetracker_password_changes_total",
            "Total number of password changes",
        );
        let email_changes = counter(
            "lifetracker_email_changes_total",
            "Total number of email changes",
        );
        let token_refreshes = counter(
            "lifetracker_token_refreshes_total",
            "Total number of token refreshes",
        );
        let profile_image_uploads = counter(
            "lifetracker_profile_image_uploads_total",
            "Total number of profile image uploads",
        );
        let profile_image_deletes = counter(
            "lifetracker_profile_image_deletes_total",
            "Total number of profile image deletions",
        );

        // --- Activity -----------------------------------------------------
        let activities_created = counter_vec(
            "lifetracker_activities_created_total",
            "Total activities created by frequency",
            &["frequency"],
        );
        let activities_deleted = counter(
            "lifetracker_activities_deleted_total",
            "Total activities deleted",
        );
        let activities_updated = counter(
            "lifetracker_activities_updated_total",
            "Total activities updated",
        );
        let activity_completions = counter_vec(
            "lifetracker_activity_completions_total",
            "Total activity completions by frequency",
            &["frequency"],
        );
        let activity_completion_reverts = counter(
            "lifetracker_activity_completion_reverts_total",
            "Total activity completion reverts",
        );
        let activity_streak_days = Histogram::with_opts(
            HistogramOpts::new(
                "lifetracker_activity_streak_days",
                "Distribution of activity streak lengths in days",
            )
            .buckets(vec![1.0, 3.0, 7.0, 14.0, 30.0, 60.0, 90.0, 180.0, 365.0]),
        )
        .expect("valid activity streak histogram");
        let active_activities = gauge(
            "lifetracker_active_activities",
            "Current number of active activities",
        );
        let activities_by_frequency = gauge_vec(
            "lifetracker_activities_by_frequency",
            "Current number of activities by frequency type",
            &["frequency"],
        );
        let activities_by_day_time = gauge_vec(
            "lifetracker_activities_by_daytime",
            "Current number of activities by day time",
            &["daytime"],
        );

        // --- Finance ------------------------------------------------------
        let transactions_created = counter_vec(
            "lifetracker_transactions_created_total",
            "Total transactions created by type and category",
            &["type", "category"],
        );
        let transaction_amount = HistogramVec::new(
            HistogramOpts::new(
                "lifetracker_transaction_amount",
                "Transaction amounts by type and category",
            )
            .buckets(vec![
                10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0, 50000.0,
            ]),
            &["type", "category"],
        )
        .expect("valid transaction amount histogram");
        let transactions_deleted = counter(
            "lifetracker_transactions_deleted_total",
            "Total transactions deleted",
        );
        let transactions_updated = counter(
            "lifetracker_transactions_updated_total",
            "Total transactions updated",
        );
        let payments_created = counter_vec(
            "lifetracker_payments_created_total",
            "Total payments created by transaction type",
            &["type"],
        );
        let payments_deleted = counter(
            "lifetracker_payments_deleted_total",
            "Total payments deleted",
        );
        let payment_amount = HistogramVec::new(
            HistogramOpts::new(
                "lifetracker_payment_amount",
                "Payment amounts by transaction type",
            )
            .buckets(vec![10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0]),
            &["type"],
        )
        .expect("valid payment amount histogram");
        let fixed_transactions_total = gauge_vec(
            "lifetracker_fixed_transactions_total",
            "Current number of fixed transactions by type",
            &["type"],
        );
        let total_income_amount = gauge(
            "lifetracker_total_income_amount",
            "Total income amount in the system",
        );
        let total_outcome_amount = gauge(
            "lifetracker_total_outcome_amount",
            "Total outcome amount in the system",
        );

        // --- Notes --------------------------------------------------------
        let notes_created = counter("lifetracker_notes_created_total", "Total notes created");
        let notes_deleted = counter("lifetracker_notes_deleted_total", "Total notes deleted");
        let notes_updated = counter("lifetracker_notes_updated_total", "Total notes updated");
        let active_notes = gauge("lifetracker_active_notes", "Current number of active notes");
        let note_content_length = Histogram::with_opts(
            HistogramOpts::new(
                "lifetracker_note_content_length",
                "Distribution of note content lengths in characters",
            )
            .buckets(vec![100.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0, 25000.0]),
        )
        .expect("valid note content histogram");
        let note_image_uploads = counter(
            "lifetracker_note_image_uploads_total",
            "Total number of note images uploaded",
        );

        // --- Sticky notes -------------------------------------------------
        let sticky_notes_created = counter(
            "lifetracker_sticky_notes_created_total",
            "Total sticky notes created",
        );
        let sticky_notes_updated = counter(
            "lifetracker_sticky_notes_updated_total",
            "Total sticky notes updated",
        );
        let sticky_notes_deleted = counter(
            "lifetracker_sticky_notes_deleted_total",
            "Total sticky notes deleted",
        );
        let active_sticky_notes = gauge(
            "lifetracker_active_sticky_notes",
            "Current number of active sticky notes",
        );

        for collector in [
            Box::new(http_request_duration.clone()) as Box<dyn Collector>,
            Box::new(http_requests_total.clone()),
            Box::new(http_errors_total.clone()),
            Box::new(user_registrations.clone()),
            Box::new(active_users.clone()),
            Box::new(auth_attempts.clone()),
            Box::new(password_changes.clone()),
            Box::new(email_changes.clone()),
            Box::new(token_refreshes.clone()),
            Box::new(profile_image_uploads.clone()),
            Box::new(profile_image_deletes.clone()),
            Box::new(activities_created.clone()),
            Box::new(activities_deleted.clone()),
            Box::new(activities_updated.clone()),
            Box::new(activity_completions.clone()),
            Box::new(activity_completion_reverts.clone()),
            Box::new(activity_streak_days.clone()),
            Box::new(active_activities.clone()),
            Box::new(activities_by_frequency.clone()),
            Box::new(activities_by_day_time.clone()),
            Box::new(transactions_created.clone()),
            Box::new(transaction_amount.clone()),
            Box::new(transactions_deleted.clone()),
            Box::new(transactions_updated.clone()),
            Box::new(payments_created.clone()),
            Box::new(payments_deleted.clone()),
            Box::new(payment_amount.clone()),
            Box::new(fixed_transactions_total.clone()),
            Box::new(total_income_amount.clone()),
            Box::new(total_outcome_amount.clone()),
            Box::new(notes_created.clone()),
            Box::new(notes_deleted.clone()),
            Box::new(notes_updated.clone()),
            Box::new(active_notes.clone()),
            Box::new(note_content_length.clone()),
            Box::new(note_image_uploads.clone()),
            Box::new(sticky_notes_created.clone()),
            Box::new(sticky_notes_updated.clone()),
            Box::new(sticky_notes_deleted.clone()),
            Box::new(active_sticky_notes.clone()),
        ] {
            if let Err(err) = registry.register(collector) {
                // Should be impossible: each metric name is unique above.
                error!(error = %err, "failed to register metric");
            }
        }

        Arc::new(Self {
            registry,
            http_request_duration,
            http_requests_total,
            http_errors_total,
            user_registrations,
            active_users,
            auth_attempts,
            password_changes,
            email_changes,
            token_refreshes,
            profile_image_uploads,
            profile_image_deletes,
            activities_created,
            activities_deleted,
            activities_updated,
            activity_completions,
            activity_completion_reverts,
            activity_streak_days,
            active_activities,
            activities_by_frequency,
            activities_by_day_time,
            transactions_created,
            transaction_amount,
            transactions_deleted,
            transactions_updated,
            payments_created,
            payments_deleted,
            payment_amount,
            fixed_transactions_total,
            total_income_amount,
            total_outcome_amount,
            notes_created,
            notes_deleted,
            notes_updated,
            active_notes,
            note_content_length,
            note_image_uploads,
            sticky_notes_created,
            sticky_notes_updated,
            sticky_notes_deleted,
            active_sticky_notes,
        })
    }

    /// Registry domains can use to register their own collectors.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    // --- HTTP -------------------------------------------------------------

    /// Record one completed request. `endpoint` is the matched route pattern
    /// (`:param` style, matching Gin's `FullPath`) or `unknown`.
    pub fn observe_request(&self, method: &str, endpoint: &str, status: u16, seconds: f64) {
        let status = status.to_string();
        self.http_request_duration
            .with_label_values(&[method, endpoint, &status])
            .observe(seconds);
        self.http_requests_total
            .with_label_values(&[method, endpoint, &status])
            .inc();
        if status.parse::<u16>().map(|s| s >= 400).unwrap_or(false) {
            self.http_errors_total
                .with_label_values(&[method, endpoint])
                .inc();
        }
    }

    // --- User & auth ------------------------------------------------------

    /// Go increments these three together only after a fully successful
    /// registration.
    pub fn record_user_registration(&self) {
        self.user_registrations.inc();
        self.active_users.inc();
        self.auth_attempts.with_label_values(&["success"]).inc();
    }

    pub fn record_auth_attempt(&self, result: &str) {
        self.auth_attempts.with_label_values(&[result]).inc();
    }

    pub fn record_password_change(&self) {
        self.password_changes.inc();
    }

    pub fn record_email_change(&self) {
        self.email_changes.inc();
    }

    pub fn record_token_refresh(&self) {
        self.token_refreshes.inc();
    }

    pub fn record_profile_image_upload(&self) {
        self.profile_image_uploads.inc();
    }

    pub fn record_profile_image_delete(&self) {
        self.profile_image_deletes.inc();
    }

    // --- Activity ---------------------------------------------------------

    pub fn record_activity_created(&self, frequency: &str, day_time: &str) {
        self.activities_created
            .with_label_values(&[frequency])
            .inc();
        self.active_activities.inc();
        self.activities_by_frequency
            .with_label_values(&[frequency])
            .inc();
        self.activities_by_day_time
            .with_label_values(&[day_time])
            .inc();
    }

    pub fn record_activity_updated(&self) {
        self.activities_updated.inc();
    }

    /// Move one activity between frequency buckets.
    pub fn shift_activity_frequency(&self, old: &str, new: &str) {
        self.activities_by_frequency.with_label_values(&[old]).dec();
        self.activities_by_frequency.with_label_values(&[new]).inc();
    }

    /// Move one activity between day-time buckets.
    pub fn shift_activity_day_time(&self, old: &str, new: &str) {
        self.activities_by_day_time.with_label_values(&[old]).dec();
        self.activities_by_day_time.with_label_values(&[new]).inc();
    }

    /// `delta` is `+1.0` when an activity becomes active, `-1.0` otherwise.
    pub fn adjust_active_activities(&self, delta: f64) {
        self.active_activities.add(delta);
    }

    pub fn record_activity_deleted(&self, frequency: &str, day_time: &str, was_active: bool) {
        self.activities_deleted.inc();
        self.activities_by_frequency
            .with_label_values(&[frequency])
            .dec();
        self.activities_by_day_time
            .with_label_values(&[day_time])
            .dec();
        if was_active {
            self.active_activities.dec();
        }
    }

    pub fn record_activity_completion(&self, frequency: &str) {
        self.activity_completions
            .with_label_values(&[frequency])
            .inc();
    }

    /// Go only observes positive current streaks.
    pub fn observe_activity_streak(&self, days: i64) {
        self.activity_streak_days.observe(days as f64);
    }

    pub fn record_activity_completion_revert(&self) {
        self.activity_completion_reverts.inc();
    }

    // --- Finance ----------------------------------------------------------

    pub fn record_transaction_created(
        &self,
        transaction_type: &str,
        category: &str,
        amount: f64,
        is_fixed: bool,
    ) {
        self.transactions_created
            .with_label_values(&[transaction_type, category])
            .inc();
        self.transaction_amount
            .with_label_values(&[transaction_type, category])
            .observe(amount);
        if is_fixed {
            self.fixed_transactions_total
                .with_label_values(&[transaction_type])
                .inc();
        }
    }

    pub fn record_transaction_updated(&self) {
        self.transactions_updated.inc();
    }

    pub fn record_transaction_deleted(&self, transaction_type: &str, was_fixed: bool) {
        self.transactions_deleted.inc();
        if was_fixed {
            self.fixed_transactions_total
                .with_label_values(&[transaction_type])
                .dec();
        }
    }

    /// Also updates the running income/outcome totals, exactly like Go.
    pub fn record_payment_created(&self, transaction_type: &str, amount: f64) {
        self.payments_created
            .with_label_values(&[transaction_type])
            .inc();
        self.payment_amount
            .with_label_values(&[transaction_type])
            .observe(amount);
        if transaction_type == "income" {
            self.total_income_amount.add(amount);
        } else {
            self.total_outcome_amount.add(amount);
        }
    }

    pub fn record_payment_deleted(&self) {
        self.payments_deleted.inc();
    }

    // --- Notes ------------------------------------------------------------

    /// `content_length` is the UTF-8 byte length, matching Go's `len(string)`.
    pub fn record_note_created(&self, content_length: usize) {
        self.notes_created.inc();
        self.active_notes.inc();
        self.note_content_length.observe(content_length as f64);
    }

    pub fn record_note_updated(&self, content_length: usize) {
        self.notes_updated.inc();
        self.note_content_length.observe(content_length as f64);
    }

    pub fn record_note_deleted(&self) {
        self.notes_deleted.inc();
        self.active_notes.dec();
    }

    pub fn record_note_image_upload(&self) {
        self.note_image_uploads.inc();
    }

    // --- Sticky notes -----------------------------------------------------

    pub fn record_sticky_note_created(&self) {
        self.sticky_notes_created.inc();
        self.active_sticky_notes.inc();
    }

    pub fn record_sticky_note_updated(&self) {
        self.sticky_notes_updated.inc();
    }

    pub fn record_sticky_note_deleted(&self) {
        self.sticky_notes_deleted.inc();
        self.active_sticky_notes.dec();
    }

    /// Gather and encode the registry in Prometheus text exposition format.
    pub fn render(&self) -> Result<String, prometheus::Error> {
        let families: Vec<MetricFamily> = self.registry.gather();
        let encoder = TextEncoder::new();
        encoder.encode_to_string(&families)
    }
}

impl std::fmt::Debug for AppMetrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppMetrics").finish_non_exhaustive()
    }
}

fn counter(name: &str, help: &str) -> Counter {
    Counter::new(name, help).expect("valid counter metric")
}

fn gauge(name: &str, help: &str) -> Gauge {
    Gauge::new(name, help).expect("valid gauge metric")
}

fn counter_vec(name: &str, help: &str, labels: &[&str]) -> CounterVec {
    CounterVec::new(Opts::new(name, help), labels).expect("valid counter vec metric")
}

fn gauge_vec(name: &str, help: &str, labels: &[&str]) -> GaugeVec {
    GaugeVec::new(Opts::new(name, help), labels).expect("valid gauge vec metric")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_http_metric_names_and_labels() {
        let metrics = AppMetrics::new();
        metrics.observe_request("GET", "/api/users/:username", 200, 0.01);
        metrics.observe_request("GET", "/api/users/:username", 404, 0.02);
        metrics.observe_request("POST", "/api/auth/login", 500, 0.03);

        let text = metrics.render().expect("render");
        assert!(text.contains("lifetracker_http_requests_total"));
        assert!(text.contains("lifetracker_http_request_duration_seconds_bucket"));
        assert!(text.contains("lifetracker_http_errors_total"));
        assert!(text.contains("method=\"GET\""));
        assert!(text.contains("endpoint=\"/api/users/:username\""));
        assert!(text.contains("status=\"404\""));
        // Default Go buckets must be preserved.
        assert!(text.contains("le=\"0.005\""));
        assert!(text.contains("le=\"10\""));
    }

    #[test]
    fn registries_are_isolated() {
        let a = AppMetrics::new();
        let b = AppMetrics::new();
        a.observe_request("GET", "/a", 200, 0.0);
        let a_text = a.render().unwrap();
        let b_text = b.render().unwrap();
        assert!(a_text.contains("endpoint=\"/a\""));
        assert!(!b_text.contains("endpoint=\"/a\""));
    }

    #[test]
    fn registers_every_ported_domain_collector_with_go_names_and_help() {
        let metrics = AppMetrics::new();
        // Labeled vectors only appear in the exposition once they have at
        // least one child; touch every one so its HELP/TYPE is emitted.
        metrics.record_auth_attempt("success");
        metrics.record_activity_created("daily", "morning");
        metrics.record_activity_completion("daily");
        metrics.record_transaction_created("expense", "Food", 10.0, true);
        metrics.record_payment_created("income", 10.0);
        let text = metrics.render().expect("render");

        for (name, kind, help) in [
            (
                "lifetracker_user_registrations_total",
                "counter",
                "Total number of user registrations",
            ),
            (
                "lifetracker_active_users",
                "gauge",
                "Current number of active users",
            ),
            (
                "lifetracker_auth_attempts_total",
                "counter",
                "Total authentication attempts by result",
            ),
            (
                "lifetracker_password_changes_total",
                "counter",
                "Total number of password changes",
            ),
            (
                "lifetracker_email_changes_total",
                "counter",
                "Total number of email changes",
            ),
            (
                "lifetracker_token_refreshes_total",
                "counter",
                "Total number of token refreshes",
            ),
            (
                "lifetracker_profile_image_uploads_total",
                "counter",
                "Total number of profile image uploads",
            ),
            (
                "lifetracker_profile_image_deletes_total",
                "counter",
                "Total number of profile image deletions",
            ),
            (
                "lifetracker_activities_created_total",
                "counter",
                "Total activities created by frequency",
            ),
            (
                "lifetracker_activities_deleted_total",
                "counter",
                "Total activities deleted",
            ),
            (
                "lifetracker_activities_updated_total",
                "counter",
                "Total activities updated",
            ),
            (
                "lifetracker_activity_completions_total",
                "counter",
                "Total activity completions by frequency",
            ),
            (
                "lifetracker_activity_completion_reverts_total",
                "counter",
                "Total activity completion reverts",
            ),
            (
                "lifetracker_activity_streak_days",
                "histogram",
                "Distribution of activity streak lengths in days",
            ),
            (
                "lifetracker_active_activities",
                "gauge",
                "Current number of active activities",
            ),
            (
                "lifetracker_activities_by_frequency",
                "gauge",
                "Current number of activities by frequency type",
            ),
            (
                "lifetracker_activities_by_daytime",
                "gauge",
                "Current number of activities by day time",
            ),
            (
                "lifetracker_transactions_created_total",
                "counter",
                "Total transactions created by type and category",
            ),
            (
                "lifetracker_transaction_amount",
                "histogram",
                "Transaction amounts by type and category",
            ),
            (
                "lifetracker_transactions_deleted_total",
                "counter",
                "Total transactions deleted",
            ),
            (
                "lifetracker_transactions_updated_total",
                "counter",
                "Total transactions updated",
            ),
            (
                "lifetracker_payments_created_total",
                "counter",
                "Total payments created by transaction type",
            ),
            (
                "lifetracker_payments_deleted_total",
                "counter",
                "Total payments deleted",
            ),
            (
                "lifetracker_payment_amount",
                "histogram",
                "Payment amounts by transaction type",
            ),
            (
                "lifetracker_fixed_transactions_total",
                "gauge",
                "Current number of fixed transactions by type",
            ),
            (
                "lifetracker_total_income_amount",
                "gauge",
                "Total income amount in the system",
            ),
            (
                "lifetracker_total_outcome_amount",
                "gauge",
                "Total outcome amount in the system",
            ),
            (
                "lifetracker_notes_created_total",
                "counter",
                "Total notes created",
            ),
            (
                "lifetracker_notes_deleted_total",
                "counter",
                "Total notes deleted",
            ),
            (
                "lifetracker_notes_updated_total",
                "counter",
                "Total notes updated",
            ),
            (
                "lifetracker_active_notes",
                "gauge",
                "Current number of active notes",
            ),
            (
                "lifetracker_note_content_length",
                "histogram",
                "Distribution of note content lengths in characters",
            ),
            (
                "lifetracker_note_image_uploads_total",
                "counter",
                "Total number of note images uploaded",
            ),
            (
                "lifetracker_sticky_notes_created_total",
                "counter",
                "Total sticky notes created",
            ),
            (
                "lifetracker_sticky_notes_updated_total",
                "counter",
                "Total sticky notes updated",
            ),
            (
                "lifetracker_sticky_notes_deleted_total",
                "counter",
                "Total sticky notes deleted",
            ),
            (
                "lifetracker_active_sticky_notes",
                "gauge",
                "Current number of active sticky notes",
            ),
        ] {
            assert!(
                text.contains(&format!("# HELP {name} {help}")),
                "missing HELP for {name}"
            );
            assert!(
                text.contains(&format!("# TYPE {name} {kind}")),
                "wrong TYPE for {name}"
            );
        }

        // Go collectors that no domain ever touches must not appear.
        assert!(!text.contains("lifetracker_time_records_created_total"));
        assert!(!text.contains("lifetracker_db_query_duration_seconds"));
    }

    #[test]
    fn records_label_values_and_buckets_like_go() {
        let metrics = AppMetrics::new();

        metrics.record_user_registration();
        metrics.record_auth_attempt("failure");
        metrics.record_token_refresh();
        metrics.record_password_change();
        metrics.record_email_change();
        metrics.record_profile_image_upload();
        metrics.record_profile_image_delete();

        metrics.record_activity_created("daily", "morning");
        metrics.record_activity_updated();
        metrics.shift_activity_frequency("daily", "weekly");
        metrics.shift_activity_day_time("morning", "evening");
        metrics.adjust_active_activities(-1.0);
        metrics.record_activity_deleted("weekly", "evening", false);
        metrics.record_activity_completion("weekly");
        metrics.observe_activity_streak(7);
        metrics.record_activity_completion_revert();

        metrics.record_transaction_created("expense", "Food", 42.5, true);
        metrics.record_transaction_updated();
        metrics.record_transaction_deleted("expense", true);
        metrics.record_payment_created("income", 1234.0);
        metrics.record_payment_created("expense", 99.0);
        metrics.record_payment_deleted();

        metrics.record_note_created(1200);
        metrics.record_note_updated(1300);
        metrics.record_note_deleted();
        metrics.record_note_image_upload();

        metrics.record_sticky_note_created();
        metrics.record_sticky_note_updated();
        metrics.record_sticky_note_deleted();

        let text = metrics.render().expect("render");

        assert!(text.contains("lifetracker_auth_attempts_total{result=\"failure\"} 1"));
        assert!(text.contains("lifetracker_activities_created_total{frequency=\"daily\"} 1"));
        assert!(text.contains("lifetracker_activity_completions_total{frequency=\"weekly\"} 1"));
        assert!(text.contains("lifetracker_activities_by_frequency{frequency=\"daily\"} 0"));
        assert!(text.contains("lifetracker_activities_by_frequency{frequency=\"weekly\"} 0"));
        assert!(text.contains("lifetracker_activities_by_daytime{daytime=\"morning\"} 0"));
        assert!(text.contains(
            "lifetracker_transactions_created_total{category=\"Food\",type=\"expense\"} 1"
        ));
        assert!(text.contains("lifetracker_payments_created_total{type=\"income\"} 1"));
        assert!(text.contains("lifetracker_total_income_amount 1234"));
        assert!(text.contains("lifetracker_total_outcome_amount 99"));

        // Exact Go bucket boundaries.
        assert!(text.contains("lifetracker_activity_streak_days_bucket{le=\"7\"} 1"));
        assert!(text.contains("lifetracker_activity_streak_days_bucket{le=\"365\"} 1"));
        assert!(text.contains(
            "lifetracker_transaction_amount_bucket{category=\"Food\",type=\"expense\",le=\"50\"} 1"
        ));
        assert!(text.contains("lifetracker_transaction_amount_bucket{category=\"Food\",type=\"expense\",le=\"50000\"} 1"));
        assert!(text.contains("lifetracker_payment_amount_bucket{type=\"income\",le=\"5000\"} 1"));
        assert!(text.contains("lifetracker_note_content_length_bucket{le=\"2500\"} 2"));
        assert!(text.contains("lifetracker_note_content_length_bucket{le=\"25000\"} 2"));
    }
}
