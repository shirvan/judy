//! Self-contained HTML rendering for a finalized standalone run report.
//!
//! The report is deliberately static: no JavaScript, remote styles, fonts,
//! images, or links are required. That keeps the artifact portable and avoids
//! turning untrusted scenario prose into active browser content.

use std::fmt::Write as _;
use std::path::Path;

use crate::scenario_report::{CriterionStatus, RunReport};

/// Write one deterministic report after the host has validated and replayed it.
///
/// Rendering is a pure view of [`RunReport`]; write failure is an execution
/// error and cannot relabel the scenario as failed.
pub fn write_report(path: &Path, report: &RunReport) -> Result<(), String> {
    let document = render(report);
    std::fs::write(path, document)
        .map_err(|error| format!("could not write HTML report {}: {error}", path.display()))
}

fn render(report: &RunReport) -> String {
    let mut html = String::with_capacity(24 * 1024);
    html.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n");
    html.push_str("<meta charset=\"utf-8\">\n");
    html.push_str(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\">\n",
    );
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    html.push_str("<title>Judy report — ");
    text(&mut html, status(report));
    html.push_str(" — ");
    text(&mut html, &report.test.title);
    html.push_str("</title>\n<style>\n");
    html.push_str(STYLE);
    html.push_str("\n</style>\n</head>\n<body>\n");
    html.push_str("<a class=\"skip\" href=\"#report\">Skip to report</a>\n");
    html.push_str("<main id=\"report\" class=\"page\">\n");
    // Keep the conclusion first and integrity last. This order lets a reader
    // answer what passed before examining mechanics, while still ending on the
    // exact identities that bind the report's accepted facts.
    render_header(&mut html, report);
    render_navigation(&mut html);
    render_test_contract(&mut html, report);
    render_criteria(&mut html, report);
    render_timeline(&mut html, report);
    render_result(&mut html, report);
    render_limitations(&mut html, report);
    render_integrity(&mut html, report);
    html.push_str("</main>\n</body>\n</html>\n");
    html
}

fn render_header(html: &mut String, report: &RunReport) {
    let class = if report.outcome.passed() { "pass" } else { "fail" };
    writeln!(html, "<header class=\"hero {class}\">").expect("String writes cannot fail");
    html.push_str("<p class=\"eyebrow\">Judy standalone verification report</p>\n");
    html.push_str("<div class=\"verdict\"><span class=\"status\">");
    text(html, status(report));
    html.push_str("</span><h1>");
    text(html, &report.test.title);
    html.push_str("</h1></div>\n<p class=\"reason\">");
    text(html, report.outcome.reason());
    html.push_str("</p>\n<dl class=\"identity\">\n<dt>Scenario</dt><dd>");
    text(html, &report.test.scenario_id);
    html.push_str("</dd><dt>Case</dt><dd>");
    text(html, &report.test.case_id);
    html.push_str("</dd><dt>Seed</dt><dd>");
    text(html, &report.test.seed);
    if report.proof.source.is_some() {
        html.push_str("</dd><dt>Target</dt><dd>Identified cursor source</dd><dt>Mode</dt><dd>Durable identified-source scenario</dd></dl>\n</header>\n");
    } else {
        html.push_str("</dd><dt>Target</dt><dd>Supplied event tape</dd><dt>Mode</dt><dd>Standalone event scenario</dd></dl>\n</header>\n");
    }
}

fn render_navigation(html: &mut String) {
    html.push_str(
        "<nav class=\"section-nav\" aria-label=\"Report sections\"><a href=\"#test\">Test</a><a href=\"#criteria\">Criteria</a><a href=\"#events\">Event flow</a><a href=\"#result\">Result</a><a href=\"#limits\">Limits</a><a href=\"#integrity\">Integrity</a></nav>\n",
    );
}

fn render_test_contract(html: &mut String, report: &RunReport) {
    html.push_str("<section id=\"test\"><h2>What Judy tested</h2><p class=\"lede\">");
    text(html, &report.test.purpose);
    html.push_str("</p><div class=\"two-column\"><article class=\"card\"><h3>Given</h3>");
    render_list(html, &report.test.given);
    html.push_str("</article><article class=\"card\"><h3>When</h3>");
    render_list(html, &report.test.when);
    html.push_str("</article></div></section>\n");
}

fn render_criteria(html: &mut String, report: &RunReport) {
    html.push_str("<section id=\"criteria\"><h2>Executable pass criteria</h2><p>These rules come from the validated scenario, not from report prose.</p><div class=\"criteria\">\n");
    for criterion in &report.criteria {
        html.push_str("<article class=\"criterion\"><div><span class=\"kind\">");
        text(html, criterion.kind.label());
        html.push_str("</span><h3>");
        text(html, &criterion.message);
        html.push_str("</h3><p class=\"identifier\">");
        text(html, &criterion.id);
        html.push_str("</p></div><details><summary>Exact rule</summary><code>");
        text(html, &criterion.exact_rule);
        html.push_str("</code></details>");
        if let Some(counterexample) = &criterion.counterexample {
            html.push_str("<p class=\"counterexample\"><strong>Counterexample:</strong> ");
            text(html, &format!("{:?}", counterexample.cause));
            html.push_str(" · ");
            text(html, &crate::scenario_report::describe_trace_point(&counterexample.start));
            html.push_str(" → ");
            text(html, &crate::scenario_report::describe_trace_point(&counterexample.end));
            html.push_str("</p>");
        }
        html.push_str("</article>\n");
    }
    html.push_str("</div></section>\n");
}

fn render_timeline(html: &mut String, report: &RunReport) {
    // These events came from the scenario input. Name the surface that was
    // tested instead of implying this mode sent requests to an external service. The fixed
    // heading and fault language preserve provenance.
    html.push_str("<section id=\"events\"><h2>Scenario input flow</h2><p>");
    if report.proof.source.is_some() {
        html.push_str("Judy acknowledged these identified-source observations in ordinal authority order. Each cursor is the opaque resume token paired with that position. This is not an AWS API emulation or Praxis integration test.");
    } else {
        html.push_str("Judy evaluated these supplied events in causal order. This is an event-driven scenario test, not an AWS API emulation or Praxis integration test.");
    }
    html.push_str("</p>");
    if report.supplied_events.is_empty() {
        html.push_str("<p class=\"empty\">No events were supplied.</p>");
    } else {
        if report.proof.source.is_some() {
            html.push_str(
                "<ol class=\"timeline\" aria-label=\"Acknowledged source events in ordinal authority order\">\n",
            );
        } else {
            html.push_str(
                "<ol class=\"timeline\" aria-label=\"Supplied event tape in causal order\">\n",
            );
        }
        for event in &report.supplied_events {
            html.push_str("<li><article><header><p class=\"step\">");
            if let Some(position) = &event.source_position {
                html.push_str("AUTHORITY ORDINAL ");
                number(html, position.ordinal);
                html.push_str(" · CURSOR ");
                text(html, &position.cursor);
                html.push_str(" · ACKNOWLEDGED INPUT");
            } else {
                html.push_str("Step ");
                number(html, event.event_index + 1);
                html.push_str(" · SUPPLIED INPUT");
            }
            html.push_str("</p><h3>");
            text(html, &event.name);
            html.push_str("</h3></header><dl class=\"event-facts\"><dt>Logical time</dt><dd>");
            number(html, event.logical_time);
            html.push_str("</dd><dt>Sequence</dt><dd>");
            number(html, event.sequence);
            html.push_str("</dd><dt>Flow</dt><dd>");
            text(html, &event.source);
            html.push_str(" → ");
            text(html, &event.subject);
            html.push_str("</dd></dl>");
            for fault in &event.proposed_faults {
                html.push_str("<aside class=\"fault\" aria-label=\"Fault proposal\"><strong>JUDY MATCHED FAULT RULE — PROPOSED, NOT AUTHORIZED OR EXECUTED</strong><span>");
                text(html, &fault.id);
                html.push_str(" · ");
                text(html, &fault.kind);
                if let Some(target) = &fault.target {
                    html.push_str(" · target ");
                    text(html, target);
                }
                html.push_str("</span></aside>");
            }
            html.push_str("</article></li>\n");
        }
        html.push_str("</ol>");
    }
    html.push_str("</section>\n");
}

fn render_result(html: &mut String, report: &RunReport) {
    let passed = report
        .criteria
        .iter()
        .filter(|criterion| criterion.status == CriterionStatus::Pass)
        .count();
    html.push_str("<section id=\"result\"><h2>Result</h2><p class=\"result-summary\"><strong>");
    text(html, status(report));
    html.push_str("</strong> · ");
    number(html, passed);
    html.push_str(" of ");
    number(html, report.criteria.len());
    html.push_str(" criteria passed · ");
    number(html, report.events_processed);
    html.push_str(" events processed</p><ul class=\"check-list\">\n");
    for criterion in &report.criteria {
        let class = match criterion.status {
            CriterionStatus::Pass => "pass",
            CriterionStatus::Fail => "fail",
            CriterionStatus::Pending => "pending",
        };
        write!(html, "<li class=\"{class}\"><strong>").expect("String writes cannot fail");
        text(html, criterion.status.label());
        html.push_str("</strong><span>");
        text(html, criterion.kind.label());
        html.push_str(" · ");
        text(html, &criterion.id);
        html.push_str(" — ");
        text(html, &criterion.message);
        html.push_str("</span></li>\n");
    }
    html.push_str("</ul></section>\n");
}

fn render_limitations(html: &mut String, report: &RunReport) {
    html.push_str(
        "<section id=\"limits\"><h2>What this run does not prove</h2><ul class=\"limits\">",
    );
    for limitation in &report.test.limitations {
        html.push_str("<li>");
        text(html, limitation);
        html.push_str("</li>");
    }
    let input_limitation = if report.proof.source.is_some() {
        "The identified fixture established cursor order and completeness only for its checked-in artifact; Judy did not independently observe the world described by those events."
    } else {
        "The standalone runner evaluated a user-supplied event tape; it did not independently verify that the supplied events happened."
    };
    for limitation in [
        input_limitation,
        "Judy's local AWS emulator was not part of this test, so this result does not assess AWS API request or response compatibility.",
        "Praxis integration was not part of this test.",
        "Matched fault rules produced proposals only; no fault was authorized or executed.",
        "Replay proves only that a fresh Judy scenario machine repeated Judy's decisions.",
    ] {
        html.push_str("<li>");
        text(html, limitation);
        html.push_str("</li>");
    }
    html.push_str("</ul></section>\n");
}

fn render_integrity(html: &mut String, report: &RunReport) {
    html.push_str("<section id=\"integrity\"><h2>Execution integrity</h2><p>This identifies the accepted evidence and confirms that a fresh scenario machine reproduced the decisions. It is not independent proof of the supplied world's truth.</p><dl class=\"proof-grid\"><dt>Replay</dt><dd><strong>");
    text(html, if report.proof.replay_verified { "PASS" } else { "FAIL" });
    html.push_str("</strong> · ");
    number(html, report.proof.replay_records);
    html.push_str(" decisions matched</dd><dt>Evidence</dt><dd>");
    number(html, report.proof.evidence_records);
    html.push_str(" hash-chained records</dd><dt>Proof ID</dt><dd><code>");
    text(html, &report.proof.proof_id);
    html.push_str("</code></dd></dl><details class=\"proof-details\"><summary>Full proof identities</summary><dl class=\"proof-grid\">");
    proof_row(html, "Run ID", &report.proof.run_id);
    proof_row(html, "Scenario digest", &report.proof.scenario_digest);
    proof_row(html, "Runtime identity digest", &report.proof.runtime_identity_digest);
    proof_row(html, "Baseline digest", &report.proof.baseline_digest);
    proof_row(html, "Evidence head", &report.proof.evidence_hash);
    proof_row(html, "Replay head", &report.proof.replay_hash);
    proof_row(html, "Semantic state digest", &report.proof.state_digest);
    if let Some(watermark) = report.proof.source_watermark {
        proof_row(
            html,
            "Supplied source watermark",
            &format!("complete through logical time {watermark}"),
        );
    }
    if let Some(source) = &report.proof.source {
        render_source_authority(html, source);
    }
    render_recovery_integrity(html, &report.proof.recovery);
    html.push_str("</dl></details>");
    if let Some(source) = &report.proof.source {
        html.push_str("<h3>This invocation's source mechanics</h3><p>These diagnostic counts are not part of the canonical source authority or portable proof identity.</p><dl class=\"proof-grid\">");
        proof_row(html, "Duplicates suppressed", &source.duplicates_suppressed.to_string());
        proof_row(html, "Deliveries buffered", &source.deliveries_buffered.to_string());
        proof_row(html, "Worker replacements", &source.worker_replacements.to_string());
        html.push_str("</dl>");
    }
    html.push_str("</section>\n");
}

fn render_source_authority(html: &mut String, source: &crate::scenario_report::SourceSummary) {
    proof_row(html, "Source authority", &source.authority_digest);
    proof_row(html, "Source identity", &source.identity_digest);
    proof_row(html, "Source instance", &source.instance_id);
    proof_row(html, "Source generation", &source.generation);
    proof_row(
        html,
        "Acknowledged source position",
        &format!(
            "{} of {} at {}",
            source.acknowledged_ordinal,
            source.final_ordinal,
            source.acknowledged_cursor.as_deref().unwrap_or("no cursor")
        ),
    );
}

fn render_recovery_integrity(
    html: &mut String,
    recovery: &crate::scenario_report::RecoverySummary,
) {
    match recovery {
        crate::scenario_report::RecoverySummary::Ephemeral => {
            proof_row(html, "Run state", "NEW / EPHEMERAL — no ledger requested");
        }
        crate::scenario_report::RecoverySummary::FreshDurable {
            ledger_path,
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        } => {
            proof_row(html, "Run state", "NEW / DURABLE — no prior checkpoint was recovered");
            proof_row(html, "Ledger path", ledger_path);
            proof_row(html, "Final checkpoint", final_checkpoint_id);
            proof_row(
                html,
                "Publications this invocation",
                &checkpoints_published_this_invocation.to_string(),
            );
        }
        crate::scenario_report::RecoverySummary::RecoveredDurable {
            ledger_path,
            recovered_checkpoint_id,
            recovered_decisions,
            publication_checkpoint_id,
            fallback_depth,
            rejected_checkpoint_ids,
            final_checkpoint_id,
            checkpoints_published_this_invocation,
        } => {
            proof_row(
                html,
                "Run state",
                if *fallback_depth > 0 {
                    "FALLBACK / DURABLE — corrupt publication rejected"
                } else {
                    "RECOVERED / DURABLE — published checkpoint reconstructed"
                },
            );
            proof_row(html, "Ledger path", ledger_path);
            proof_row(html, "Recovery checkpoint", recovered_checkpoint_id);
            proof_row(html, "Recovered decisions", &recovered_decisions.to_string());
            if *fallback_depth > 0 {
                proof_row(html, "Publication checkpoint", publication_checkpoint_id);
                proof_row(html, "Fallback depth", &fallback_depth.to_string());
                proof_row(html, "Rejected checkpoints", &rejected_checkpoint_ids.join(", "));
            }
            proof_row(html, "Final checkpoint", final_checkpoint_id);
            proof_row(
                html,
                "Publications this invocation",
                &checkpoints_published_this_invocation.to_string(),
            );
        }
    }
}

fn proof_row(html: &mut String, label: &str, value: &str) {
    html.push_str("<dt>");
    text(html, label);
    html.push_str("</dt><dd><code>");
    text(html, value);
    html.push_str("</code></dd>");
}

fn render_list(html: &mut String, values: &[String]) {
    html.push_str("<ol>");
    for value in values {
        html.push_str("<li>");
        text(html, value);
        html.push_str("</li>");
    }
    html.push_str("</ol>");
}

const fn status(report: &RunReport) -> &'static str {
    report.outcome.label()
}

fn number(html: &mut String, value: impl std::fmt::Display) {
    write!(html, "{value}").expect("String writes cannot fail");
}

/// Escape for both HTML text and quoted attribute values.
///
/// Dynamic report values are currently inserted only into text nodes. Escaping
/// all five special characters anyway makes this helper safe if a future edit
/// moves a value into a quoted attribute without weakening the boundary.
fn text(html: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            _ => html.push(character),
        }
    }
}

const STYLE: &str = r#"
:root { color-scheme: light; --ink:#172033; --muted:#596579; --paper:#f4f6fa; --card:#fff; --line:#d9dfeb; --blue:#3157d5; --pass:#18794e; --pass-bg:#eaf8f1; --fail:#b42318; --fail-bg:#fff0ee; --amber:#8a4b08; --amber-bg:#fff7e6; }
* { box-sizing:border-box; }
body { margin:0; background:var(--paper); color:var(--ink); font:16px/1.55 ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif; }
.skip { position:absolute; left:-9999px; } .skip:focus { left:1rem; top:1rem; z-index:2; padding:.6rem 1rem; background:#fff; }
.page { width:min(1080px,calc(100% - 2rem)); margin:2rem auto 5rem; }
.hero { border-top:8px solid var(--blue); background:var(--card); border-radius:16px; padding:clamp(1.4rem,4vw,3rem); box-shadow:0 16px 40px #17203312; }
.hero.pass { border-color:var(--pass); } .hero.fail { border-color:var(--fail); }
.eyebrow,.step,.kind { margin:0; color:var(--muted); font-size:.78rem; font-weight:800; letter-spacing:.08em; text-transform:uppercase; }
.verdict { display:flex; align-items:baseline; gap:1rem; flex-wrap:wrap; } .verdict h1 { margin:.2rem 0; font-size:clamp(1.8rem,5vw,3.4rem); line-height:1.08; }
.status { border-radius:999px; padding:.3rem .75rem; font-weight:900; background:var(--pass-bg); color:var(--pass); } .fail .status { background:var(--fail-bg); color:var(--fail); }
.reason,.lede { font-size:1.1rem; max-width:76ch; }
.identity,.event-facts,.proof-grid { display:grid; grid-template-columns:max-content minmax(0,1fr); gap:.3rem 1rem; } dt { color:var(--muted); font-weight:700; } dd { margin:0; overflow-wrap:anywhere; }
.section-nav { display:flex; flex-wrap:wrap; gap:.6rem; padding:1rem 0; position:sticky; top:0; z-index:1; background:var(--paper); } .section-nav a { color:var(--blue); background:var(--card); border:1px solid var(--line); border-radius:999px; padding:.35rem .75rem; text-decoration:none; font-weight:700; }
section { scroll-margin-top:5rem; margin-top:1rem; padding:clamp(1.2rem,3vw,2rem); background:var(--card); border:1px solid var(--line); border-radius:14px; } section h2 { margin-top:0; font-size:1.45rem; }
.two-column { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:1rem; } .card,.criterion { border:1px solid var(--line); border-radius:10px; padding:1rem; } .card h3,.criterion h3 { margin:.2rem 0; }
.criteria { display:grid; gap:.75rem; } .criterion { display:grid; grid-template-columns:minmax(0,1fr) minmax(12rem,.7fr); gap:1rem; align-items:start; } .identifier,code { font-family:ui-monospace,SFMono-Regular,Consolas,monospace; overflow-wrap:anywhere; } .identifier { color:var(--muted); }
details { border:1px solid var(--line); border-radius:8px; padding:.55rem .7rem; } summary { cursor:pointer; font-weight:750; } details code { display:block; margin-top:.5rem; }
.timeline { list-style:none; margin:1.5rem 0 0 .7rem; padding:0 0 0 2rem; border-left:3px solid var(--line); counter-reset:event; }
.timeline > li { counter-increment:event; position:relative; padding:0 0 1.2rem 1rem; } .timeline > li:last-child { padding-bottom:0; }
.timeline > li::before { content:counter(event); position:absolute; left:-3.1rem; top:.2rem; width:2rem; height:2rem; display:grid; place-items:center; border-radius:50%; background:var(--blue); color:#fff; font-weight:900; border:4px solid var(--paper); }
.timeline article { border:1px solid var(--line); border-radius:10px; padding:1rem; } .timeline h3 { margin:.1rem 0 .7rem; }
.fault { display:grid; gap:.15rem; margin-top:1rem; padding:.8rem; border-left:5px solid var(--amber); background:var(--amber-bg); color:var(--amber); }
.result-summary { font-size:1.12rem; } .check-list,.limits { display:grid; gap:.55rem; padding-left:1.2rem; } .check-list { list-style:none; padding:0; } .check-list li { display:grid; grid-template-columns:5.5rem 1fr; gap:.75rem; border-radius:8px; padding:.65rem .8rem; background:var(--paper); } .check-list .pass strong { color:var(--pass); } .check-list .fail strong { color:var(--fail); } .check-list .pending strong { color:var(--amber); }
.proof-details { margin-top:1rem; } .empty { color:var(--muted); font-style:italic; }
@media (max-width:700px) { .two-column,.criterion { grid-template-columns:1fr; } .identity,.event-facts,.proof-grid { grid-template-columns:1fr; gap:.05rem; } dd { margin-bottom:.6rem; } .section-nav { position:static; } }
@media print { body { background:#fff; font-size:11pt; } .page { width:100%; margin:0; } .hero,section { box-shadow:none; break-inside:avoid; } .section-nav,.skip { display:none; } details { break-inside:avoid; } }
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario_report::{
        CriterionKind, HostOutcome, ProofSummary, ProposedFault, RecoverySummary, ReportCriterion,
        SuppliedEvent, TestDeclaration,
    };

    fn hostile_report() -> RunReport {
        let hostile = "</title><script>alert(&quot;owned&quot;)</script>&\"'".to_owned();
        RunReport {
            outcome: HostOutcome::pass(hostile.clone()),
            test: TestDeclaration {
                scenario_id: hostile.clone(),
                case_id: hostile.clone(),
                seed: hostile.clone(),
                title: hostile.clone(),
                purpose: hostile.clone(),
                given: vec![hostile.clone()],
                when: vec![hostile.clone()],
                limitations: vec![hostile.clone()],
            },
            criteria: vec![ReportCriterion {
                kind: CriterionKind::Invariant,
                id: hostile.clone(),
                message: hostile.clone(),
                exact_rule: hostile.clone(),
                status: CriterionStatus::Pass,
                counterexample: None,
            }],
            supplied_events: vec![SuppliedEvent {
                event_index: 0,
                sequence: 1,
                logical_time: 1,
                source_position: None,
                name: hostile.clone(),
                source: hostile.clone(),
                subject: hostile.clone(),
                proposed_faults: vec![ProposedFault {
                    id: hostile.clone(),
                    kind: hostile.clone(),
                    target: Some(hostile.clone()),
                }],
                model_updates: Vec::new(),
                intermediate_checks: Vec::new(),
            }],
            events_processed: 1,
            proof: ProofSummary {
                proof_id: hostile.clone(),
                run_id: hostile.clone(),
                scenario_digest: hostile.clone(),
                runtime_identity_digest: hostile.clone(),
                baseline_digest: hostile.clone(),
                evidence_records: 1,
                evidence_hash: hostile.clone(),
                replay_records: 1,
                replay_hash: hostile,
                replay_verified: true,
                source_watermark: None,
                state_digest: "state".to_owned(),
                recovery: RecoverySummary::Ephemeral,
                source: None,
            },
        }
    }

    #[test]
    fn dynamic_text_is_escaped_and_cannot_add_active_content() {
        let html = render(&hostile_report());
        assert!(!html.contains("<script"));
        assert!(!html.contains("</title><script>"));
        assert!(!html.contains("javascript:"));
        assert!(!html.contains("onload="));
        assert!(html.contains("&lt;/title&gt;&lt;script&gt;"));
        assert!(html.contains("&amp;&quot;"));
        assert!(html.contains("&quot;&#39;"));
    }

    #[test]
    fn document_is_static_self_contained_and_deterministic() {
        let report = hostile_report();
        let first = render(&report);
        let second = render(&report);
        assert_eq!(first, second);
        assert!(first.contains("Content-Security-Policy"));
        assert!(first.contains("default-src 'none'"));
        assert!(!first.contains("<script"));
        assert!(!first.contains("http://"));
        assert!(!first.contains("https://"));
        assert!(!first.contains(" src="));
    }
}
