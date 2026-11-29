use corral_engine::Op;
use corral_protocol::detail::{DetailBody, DetailGet, DetailRef};

use super::Fixture;
use crate::views::detail;

#[test]
fn usage_detail_serves_local_day_totals_and_group_coverage_without_raw_rows() {
    use corral_types::{Usage, UsageBy, UsageToken};

    let fixture = Fixture::new();
    fixture.project();
    let task = fixture.named_task("document local usage", Some("demo"));
    let engine = fixture.shared.engine().unwrap();
    let mut run = fixture.dispatch(&task);
    run.started = "2026-02-01T20:00:00Z".parse().unwrap();
    run.profile = "shared-profile".into();
    engine.store.update_run(&run).unwrap();
    let mut no_usage = run.clone();
    no_usage.id = "R2".into();
    engine.store.insert_run(&no_usage).unwrap();

    for (at, input) in [
        ("2026-02-01T21:59:00Z", 19), // Previous local day; omitted.
        ("2026-02-01T22:00:00Z", 11), // Inclusive start.
        ("2026-02-02T22:00:00Z", 23), // Exclusive end.
    ] {
        engine
            .record_usage(&Usage {
                task: Some(task.clone()),
                run: Some(run.id.clone()),
                at: at.parse().unwrap(),
                model: "test-model".into(),
                profile: Some(run.profile.clone()),
                input,
                ..Usage::default()
            })
            .unwrap();
    }
    // Same shape as Pi's `usage add`: subscription usage reports tokens but
    // no billed amount. An API request can supply both tokens and reported USD.
    for (model, billing, usd, output, cache_read, cache_write) in [
        (
            "openai-codex/gpt-6.2-sol",
            "subscription",
            None,
            2_000_000,
            500_000,
            1_000_000,
        ),
        (
            "anthropic-api/claude-sonnet-4-6",
            "api",
            Some(0.125),
            0,
            0,
            0,
        ),
    ] {
        let explicit_zero_tokens = if billing == "api" {
            [
                UsageToken::Output,
                UsageToken::CacheRead,
                UsageToken::CacheWrite,
            ]
            .into()
        } else {
            Default::default()
        };
        fixture.apply(Op::UsageAdd {
            usage: Usage {
                task: Some(task.clone()),
                run: Some(run.id.clone()),
                at: "2026-02-02T12:00:00Z".parse().unwrap(),
                model: model.into(),
                input: 1_000_000,
                output,
                cache_read,
                cache_write,
                explicit_zero_tokens,
                usd,
                billing: Some(billing.into()),
                ..Usage::default()
            },
        });
    }
    let get = |from: &str, to: &str| DetailGet {
        target: DetailRef::UsageSeries {
            from: from.into(),
            to: to.into(),
            by: Some(UsageBy::Profile),
            utc_offset_minutes: 120,
            time_zone: None,
        },
        etag: None,
        page: None,
    };
    // Both runs started on the prior local day, so their cohort is outside Feb 2.
    let reply = detail(&fixture.shared, get("2026-02-02", "2026-02-03")).unwrap();
    let Some(DetailBody::UsageSeries(series)) = reply.body else {
        panic!("expected grouped usage")
    };
    let [day] = series.days.as_slice() else {
        panic!("expected one local day")
    };
    assert_eq!(day.day, "2026-02-02");
    let total = &day.summary.total;
    assert_eq!((total.input, total.requests), (2_000_011, 3));
    assert_eq!((total.usd, total.priced_requests), (Some(0.125), 1));
    // Catalog total: $24.55 subscription equivalent + $3 API equivalent;
    // the unknown model and the separately reported USD aren't added to it.
    assert!((total.estimate_usd.unwrap() - 27.55).abs() < 1e-9);
    assert_eq!(total.estimated_requests, 2);
    assert_eq!(total.estimate_missing_token_requests, 1);
    assert_eq!(
        total.estimate_sources,
        [
            corral_types::pricing::CATALOG_SOURCE.to_owned(),
            corral_types::pricing::CATALOG_SUPPLEMENTAL_SOURCE.to_owned()
        ]
        .into()
    );
    assert_eq!((day.summary.covered_runs, day.summary.total_runs), (0, 0));
    let [group] = day.summary.groups.as_slice() else {
        panic!("expected one profile")
    };
    assert_eq!(group.key.as_deref(), Some("shared-profile"));
    assert_eq!(&group.total, total);
    assert_eq!((group.covered_runs, group.total_runs), (Some(0), Some(0)));

    let previous = detail(&fixture.shared, get("2026-02-01", "2026-02-02")).unwrap();
    let Some(DetailBody::UsageSeries(series)) = previous.body else {
        panic!("expected grouped usage")
    };
    let day = &series.days[0];
    assert_eq!(day.summary.total.input, 19);
    assert_eq!(day.summary.total.estimate_usd, None);
    assert_eq!(day.summary.total.estimated_requests, 0);
    assert_eq!(day.summary.total.estimate_missing_token_requests, 1);
    assert_eq!((day.summary.covered_runs, day.summary.total_runs), (1, 2));
    let group = &day.summary.groups[0];
    assert_eq!((group.covered_runs, group.total_runs), (Some(1), Some(2)));

    let mut request = get("2026-02-01", "2026-05-13");
    let first = detail(&fixture.shared, request.clone()).unwrap();
    request.page = first.next;
    assert!(request.page.is_some());
    let Some(DetailBody::UsageSeries(first)) = first.body else {
        panic!("expected first page")
    };
    assert_eq!(first.days.len(), 100);
    assert_eq!(first.days[0].day, "2026-02-01");
    assert_eq!(first.days[99].day, "2026-05-11");
    let last = detail(&fixture.shared, request).unwrap();
    assert!(last.next.is_none());
    let Some(DetailBody::UsageSeries(last)) = last.body else {
        panic!("expected final page")
    };
    assert_eq!(last.days.len(), 1);
    assert_eq!(last.days[0].day, "2026-05-12");
    assert_eq!(
        last.days[0].summary,
        corral_types::UsageSummary {
            total: corral_types::UsageTotal {
                estimate_metadata_available: true,
                input_requests: Some(0),
                output_requests: Some(0),
                cache_read_requests: Some(0),
                cache_write_requests: Some(0),
                ..Default::default()
            },
            ..Default::default()
        }
    );
    assert!(detail(&fixture.shared, get("2026-01-01", "2027-01-03")).is_err());
}

#[test]
fn named_usage_zone_buckets_and_bounds_follow_the_clock_change() {
    let fixture = Fixture::new();
    let engine = fixture.shared.engine().unwrap();
    for (at, input) in [
        ("2026-03-08T05:00:00Z", 1), // First midnight, still EST.
        ("2026-03-09T03:59:59Z", 2),
        ("2026-03-09T04:00:00Z", 4), // Next midnight, now EDT.
        ("2026-03-10T04:00:00Z", 8), // Exclusive upper bound.
    ] {
        engine
            .record_usage(&corral_types::Usage {
                at: at.parse().unwrap(),
                model: "test-model".into(),
                input,
                ..Default::default()
            })
            .unwrap();
    }
    let query = serde_json::from_value(serde_json::json!({
        "kind": "usage_series", "from": "2026-03-08", "to": "2026-03-10",
        "utc_offset_minutes": -300, "time_zone": "America/New_York"
    }))
    .unwrap();
    let reply = detail(&fixture.shared, query).unwrap();
    let Some(DetailBody::UsageSeries(series)) = reply.body else {
        panic!("expected usage series");
    };
    let totals: Vec<_> = series
        .days
        .iter()
        .map(|day| (day.day.as_str(), day.summary.total.input))
        .collect();
    assert_eq!(totals, [("2026-03-08", 3), ("2026-03-09", 4)]);
}
