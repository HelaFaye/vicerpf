//! Read-only validation and inspection for the v1 DirectStorage access-profile sidecar.
//!
//! This module intentionally does not open archives, map offsets to entries, or generate
//! repack/prefetch plans. The current runtime exporter does not provide source fingerprints.

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;

const FORMAT: &str = "repack.upload/access-profile";
const MAX_PROFILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RANGES: usize = 250_000;
const EXACT_BIN_BYTES: u64 = 65_536;

#[derive(Debug, Default)]
struct Summary {
    producer: String,
    ranges: u64,
    exact_ranges: u64,
    source_span_ranges: u64,
    address_only_ranges: u64,
    sources: u64,
    title_relative_sources: u64,
    outside_title_sources: u64,
    unknown_sources: u64,
    fingerprinted_sources: u64,
    ranges_complete: bool,
    dropped_events: u64,
    file_requests: u64,
    file_bytes: u64,
    memory_requests: u64,
    memory_bytes: u64,
    unattributed_memory_requests: u64,
    mapping_blockers: Vec<&'static str>,
}

pub fn inspect(path: &Path, json_output: bool) -> Result<()> {
    let file = fs::File::open(path).context("opening access profile")?;
    let metadata = file.metadata().context("reading access-profile metadata")?;
    ensure!(metadata.is_file(), "access profile is not a regular file");
    ensure!(
        metadata.len() <= MAX_PROFILE_BYTES,
        "access profile exceeds the 64 MiB inspection limit"
    );
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("reading access profile")?;
    ensure!(
        bytes.len() as u64 <= MAX_PROFILE_BYTES,
        "access profile exceeds the 64 MiB inspection limit"
    );
    let value: Value = serde_json::from_slice(&bytes).context("parsing access-profile JSON")?;
    let summary = validate(&value)?;

    if json_output {
        let blockers: Vec<&str> = summary.mapping_blockers.clone();
        println!(
            "{}",
            serde_json::json!({
                "format": "vicerpf/access-profile-inspection",
                "format_version": 1,
                "valid": true,
                "producer": summary.producer,
                "ranges": summary.ranges,
                "precision": {
                    "exact": summary.exact_ranges,
                    "source_span": summary.source_span_ranges,
                    "address_only": summary.address_only_ranges
                },
                "sources": {
                    "total": summary.sources,
                    "title_relative": summary.title_relative_sources,
                    "outside_title": summary.outside_title_sources,
                    "unknown": summary.unknown_sources,
                    "with_size_and_sha256": summary.fingerprinted_sources
                },
                "source_identity": {
                    "quality": source_identity_quality(&summary),
                    "verified_against_archive": false
                },
                "coverage": {
                    "ranges_complete": summary.ranges_complete,
                    "dropped_event_count": summary.dropped_events,
                    "event_sources": [
                        "directstorage_file_source",
                        "directstorage_explicit_memory_source"
                    ],
                    "cpu_loads": "not_observed",
                    "gpu_shader_loads": "not_observed",
                    "ordinary_file_io": "not_observed"
                },
                "totals": {
                    "file_requests": summary.file_requests,
                    "file_bytes": summary.file_bytes,
                    "memory_requests": summary.memory_requests,
                    "memory_bytes": summary.memory_bytes,
                    "unattributed_memory_requests": summary.unattributed_memory_requests
                },
                "archive_mapping": { "status": "not_attempted", "performed": false },
                "optimization_allowed": false,
                "repack_plan_generated": false,
                "mapping_blockers": blockers
            })
        );
    } else {
        println!("Access profile: valid v1");
        println!("Producer: {}", summary.producer);
        println!(
            "Ranges: {} ({} exact, {} approximate source-span, {} address-only)",
            summary.ranges, summary.exact_ranges, summary.source_span_ranges, summary.address_only_ranges
        );
        println!(
            "Sources: {} ({} title-relative, {} outside-title, {} unknown; {} with size + SHA-256)",
            summary.sources,
            summary.title_relative_sources,
            summary.outside_title_sources,
            summary.unknown_sources,
            summary.fingerprinted_sources
        );
        println!(
            "Coverage: {}{}",
            if summary.ranges_complete { "complete for declared DirectStorage events" } else { "incomplete" },
            if summary.dropped_events == 0 {
                String::new()
            } else {
                format!(" ({} dropped events)", summary.dropped_events)
            }
        );
        println!(
            "File source: {} requests, {} bytes; memory source: {} requests, {} bytes ({} unattributed)",
            summary.file_requests,
            summary.file_bytes,
            summary.memory_requests,
            summary.memory_bytes,
            summary.unattributed_memory_requests
        );
        println!(
            "Source identity: {} (not verified against a local archive)",
            source_identity_quality(&summary)
        );
        println!("Archive mapping: not attempted; this command is read-only.");
        println!("Optimization/repack/prefetch: not allowed or performed.");
        for blocker in &summary.mapping_blockers {
            println!("Mapping blocker: {blocker}");
        }
        println!("CPU loads, GPU shader loads and ordinary file I/O are not observed by this profile.");
    }
    Ok(())
}

fn validate(profile: &Value) -> Result<Summary> {
    let root = object(profile, "profile")?;
    ensure!(string(root, "format", "profile")? == FORMAT, "unsupported access-profile format");
    ensure!(number(root, "format_version", "profile")? == 1, "unsupported access-profile version");

    let producer = object(required(root, "producer", "profile")?, "producer")?;
    let producer_name = string(producer, "name", "producer")?;
    ensure!(
        producer_name == "OpenEra" || producer_name == "SixEra",
        "unsupported access-profile producer"
    );
    ensure!(
        string(producer, "instrumentation", "producer")? == "directstorage-source-v1",
        "unsupported access-profile instrumentation"
    );
    let revision = required(producer, "revision", "producer")?;
    ensure!(
        revision.is_null() || revision.as_str().is_some(),
        "producer.revision must be a string or null"
    );

    let run = object(required(root, "run", "profile")?, "run")?;
    for key in ["started_at", "ended_at", "game_build", "workload_id"] {
        nullable_string(run, key, "run")?;
    }
    let _cache_state = string(run, "cache_state", "run")?;
    let storage = object(required(run, "storage", "run")?, "run.storage")?;
    let _medium = string(storage, "medium", "run.storage")?;
    nullable_string(storage, "device", "run.storage")?;
    nullable_string(storage, "filesystem", "run.storage")?;
    let host = object(required(run, "host", "run")?, "run.host")?;
    ensure!(string(host, "os", "run.host")? == "Windows", "unsupported access-profile host OS");
    ensure!(
        string(host, "architecture", "run.host")? == "x86_64",
        "unsupported access-profile host architecture"
    );

    let coverage = object(required(root, "coverage", "profile")?, "coverage")?;
    let event_sources = required(coverage, "event_sources", "coverage")?
        .as_array()
        .context("coverage.event_sources must be an array")?;
    ensure!(event_sources.len() == 2, "coverage.event_sources must contain exactly two event classes");
    let observed: BTreeSet<&str> = event_sources
        .iter()
        .map(|v| v.as_str().context("coverage.event_sources contains a non-string"))
        .collect::<std::result::Result<_, _>>()?;
    ensure!(
        observed == BTreeSet::from([
            "directstorage_file_source",
            "directstorage_explicit_memory_source"
        ]),
        "unsupported access-profile event sources"
    );
    ensure!(string(coverage, "cpu_loads", "coverage")? == "not_observed", "unexpected CPU coverage");
    ensure!(
        string(coverage, "gpu_shader_loads", "coverage")? == "not_observed",
        "unexpected GPU coverage"
    );
    ensure!(
        string(coverage, "ordinary_file_io", "coverage")? == "not_observed",
        "unexpected ordinary-file-I/O coverage"
    );
    ensure!(string(coverage, "sampling", "coverage")? == "unsampled", "unsupported sampling semantics");
    ensure!(
        string(coverage, "duration_semantics", "coverage")?
            == "source_operation_time_inclusive_per_touched_bucket",
        "unsupported duration semantics"
    );

    let ranges = required(root, "ranges", "profile")?
        .as_array()
        .context("ranges must be an array")?;
    ensure!(ranges.len() <= MAX_RANGES, "access profile exceeds the 250,000 range limit");
    ensure!(
        number(coverage, "range_count", "coverage")? == ranges.len() as u64,
        "coverage.range_count does not match ranges"
    );
    ensure!(
        number(coverage, "omitted_range_count", "coverage")? == 0,
        "v1 profiles with omitted ranges are not supported"
    );
    let dropped_events = number(coverage, "dropped_event_count", "coverage")?;
    let ranges_complete = required(coverage, "ranges_complete", "coverage")?
        .as_bool()
        .context("coverage.ranges_complete must be a boolean")?;
    ensure!(
        ranges_complete == (dropped_events == 0),
        "coverage.ranges_complete conflicts with dropped_event_count"
    );

    let sources = required(root, "sources", "profile")?
        .as_array()
        .context("sources must be an array")?;
    ensure!(sources.len() <= 65_536, "access profile exceeds the 65,536 source limit");
    let mut source_ids = BTreeMap::<String, &'static str>::new();
    let mut title_relative_sources = 0_u64;
    let mut outside_title_sources = 0_u64;
    let mut unknown_sources = 0_u64;
    let mut fingerprinted_sources = 0_u64;

    for source in sources {
        let source = object(source, "source")?;
        let id = string(source, "source_id", "source")?;
        ensure!(!id.is_empty() && id.len() <= 64, "source_id is empty or too long");
        let scope = string(source, "path_scope", "source")?;
        let scope_kind = match scope {
            "title_relative" => {
                title_relative_sources += 1;
                let path = required(source, "path", "source")?
                    .as_str()
                    .context("title-relative source path must be a string")?;
                ensure!(safe_relative_path(path), "source path is not a safe title-relative path");
                "title_relative"
            }
            "outside_title" => {
                outside_title_sources += 1;
                ensure!(required(source, "path", "source")?.is_null(), "outside-title source path must be null");
                "outside_title"
            }
            "unknown" => {
                unknown_sources += 1;
                ensure!(required(source, "path", "source")?.is_null(), "unknown source path must be null");
                "unknown"
            }
            _ => bail!("unsupported source path_scope"),
        };

        let size = optional_u64(source, "size_bytes", "source")?;
        let sha = required(source, "sha256", "source")?;
        let has_sha = if sha.is_null() {
            false
        } else {
            let value = sha.as_str().context("source.sha256 must be a string or null")?;
            ensure!(
                value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()),
                "source.sha256 must be 64 hexadecimal characters"
            );
            true
        };
        if scope_kind == "title_relative" && size.is_some() && has_sha {
            fingerprinted_sources += 1;
        }
        ensure!(
            source_ids.insert(id.to_owned(), scope_kind).is_none(),
            "duplicate source_id"
        );
    }

    let mut summary = Summary {
        producer: producer_name.to_owned(),
        ranges: ranges.len() as u64,
        sources: sources.len() as u64,
        title_relative_sources,
        outside_title_sources,
        unknown_sources,
        fingerprinted_sources,
        ranges_complete,
        dropped_events,
        ..Summary::default()
    };

    let mut range_file_requests = 0_u64;
    let mut range_memory_requests = 0_u64;
    let mut range_file_bytes = 0_u64;
    let mut exact_memory_bytes = 0_u64;
    let mut address_only_memory_requests = 0_u64;

    for range in ranges {
        let range = object(range, "range")?;
        let precision = string(range, "precision", "range")?;
        let source_id = required(range, "source_id", "range")?;
        let offset = required(range, "offset_bytes", "range")?;
        let file_requests = number(range, "file_requests", "range")?;
        let file_bytes = number(range, "file_bytes", "range")?;
        let memory_requests = number(range, "memory_requests", "range")?;
        let memory_bytes = number(range, "memory_bytes", "range")?;
        let _duration_ns = number(range, "duration_ns", "range")?;
        let allowed_fields: &[&str] = match precision {
            "exact" => &[
                "source_id", "precision", "offset_bytes", "bin_size_bytes", "file_requests",
                "file_bytes", "memory_requests", "memory_bytes", "duration_ns"
            ],
            "source_span" | "address_only" => &[
                "source_id", "precision", "offset_bytes", "extent_bytes", "file_requests",
                "file_bytes", "memory_requests", "memory_bytes", "duration_ns"
            ],
            _ => bail!("unsupported range precision"),
        };
        ensure!(
            range.keys().all(|key| allowed_fields.contains(&key.as_str())),
            "range contains an unsupported field (possible private address or unrecognized metadata)"
        );

        range_file_requests = checked_add(range_file_requests, file_requests, "file request count")?;
        range_memory_requests = checked_add(range_memory_requests, memory_requests, "memory request count")?;
        range_file_bytes = checked_add(range_file_bytes, file_bytes, "file byte count")?;
        ensure!(
            (file_requests == 0) == (file_bytes == 0),
            "range file request and byte counters are inconsistent"
        );
        ensure!(
            (memory_requests == 0) == (memory_bytes == 0),
            "range memory request and byte counters are inconsistent"
        );
        ensure!(
            file_requests != 0 || memory_requests != 0,
            "range contains no observed requests"
        );
        ensure!(
            file_bytes != 0 || memory_bytes != 0,
            "range contains no observed bytes"
        );

        match precision {
            "exact" => {
                exact_memory_bytes = checked_add(exact_memory_bytes, memory_bytes, "exact memory byte count")?;
                let id = source_id.as_str().context("exact range source_id must be a string")?;
                ensure!(source_ids.contains_key(id), "exact range references an unknown source_id");
                let offset = offset.as_u64().context("exact range offset_bytes must be an unsigned integer")?;
                ensure!(offset % EXACT_BIN_BYTES == 0, "exact range offset is not 64 KiB aligned");
                let bin_size = number(range, "bin_size_bytes", "range")?;
                ensure!(bin_size == EXACT_BIN_BYTES, "exact range bin_size_bytes must be 65536");
                ensure_range_fits(offset, bin_size, "exact range")?;
                ensure!(!range.contains_key("extent_bytes"), "exact range must not have extent_bytes");
                summary.exact_ranges += 1;
            }
            "source_span" => {
                let id = source_id.as_str().context("source-span range source_id must be a string")?;
                ensure!(source_ids.contains_key(id), "source-span range references an unknown source_id");
                let offset = offset.as_u64().context("source-span offset_bytes must be an unsigned integer")?;
                let extent = number(range, "extent_bytes", "range")?;
                ensure!(extent > 0, "source-span extent_bytes must be positive");
                ensure_range_fits(offset, extent, "source-span range")?;
                ensure!(!range.contains_key("bin_size_bytes"), "source-span range must not have bin_size_bytes");
                ensure!(file_requests == 0 && file_bytes == 0, "source-span ranges cannot count file-source reads");
                ensure!(
                    memory_requests > 0 && memory_bytes > 0,
                    "source-span ranges must describe an observed memory-source read"
                );
                summary.source_span_ranges += 1;
            }
            "address_only" => {
                ensure!(source_id.is_null(), "address-only range source_id must be null");
                ensure!(offset.is_null(), "address-only range offset_bytes must be null");
                ensure!(number(range, "extent_bytes", "range")? > 0, "address-only extent_bytes must be positive");
                ensure!(!range.contains_key("bin_size_bytes"), "address-only range must not have bin_size_bytes");
                ensure!(file_requests == 0 && file_bytes == 0, "address-only ranges cannot count file-source reads");
                ensure!(
                    memory_requests > 0 && memory_bytes > 0,
                    "address-only ranges must describe an observed memory-source read"
                );
                ensure!(
                    !range.keys().any(|key| key.to_ascii_lowercase().contains("address")),
                    "address-only range must not serialize a process address"
                );
                address_only_memory_requests =
                    checked_add(address_only_memory_requests, memory_requests, "unattributed memory request count")?;
                summary.address_only_ranges += 1;
            }
            _ => bail!("unsupported range precision"),
        }
    }

    let totals = object(required(root, "totals", "profile")?, "totals")?;
    summary.file_requests = number(totals, "file_requests", "totals")?;
    summary.file_bytes = number(totals, "file_bytes", "totals")?;
    summary.memory_requests = number(totals, "memory_requests", "totals")?;
    summary.memory_bytes = number(totals, "memory_bytes", "totals")?;
    summary.unattributed_memory_requests = number(totals, "unattributed_memory_requests", "totals")?;
    ensure!(
        (summary.file_requests == 0) == (summary.file_bytes == 0),
        "run-level file request and byte totals are inconsistent"
    );
    ensure!(
        (summary.memory_requests == 0) == (summary.memory_bytes == 0),
        "run-level memory request and byte totals are inconsistent"
    );
    ensure!(
        number(totals, "dropped_event_count", "totals")? == dropped_events,
        "totals.dropped_event_count conflicts with coverage"
    );
    // File-source bytes partition the source offsets, so exact file buckets must account for
    // every successful file byte. Memory-source bucket counters have different semantics:
    // exact ranges partition attributed bytes, while source_span/address_only observations are
    // represented as one full extent whose counters include each touched 64 KiB bucket. Their
    // summed bytes can therefore exceed run-level memory_bytes, even for a complete profile.
    ensure!(range_file_bytes <= summary.file_bytes, "range file_bytes exceed the run total");
    if dropped_events == 0 {
        ensure!(range_file_bytes == summary.file_bytes, "complete range file_bytes do not match totals");
        ensure!(
            range_file_requests >= summary.file_requests,
            "range file_requests are fewer than the run total"
        );
        ensure!(
            range_memory_requests >= summary.memory_requests,
            "range memory_requests are fewer than the run total"
        );
        ensure!(
            address_only_memory_requests >= summary.unattributed_memory_requests,
            "address-only bucket requests are fewer than the run total"
        );
    }
    ensure!(
        exact_memory_bytes <= summary.memory_bytes,
        "exact memory range bytes exceed run-level memory bytes"
    );
    ensure!(
        summary.unattributed_memory_requests <= summary.memory_requests,
        "unattributed memory requests exceed total memory requests"
    );

    if summary.address_only_ranges != 0 {
        summary.mapping_blockers.push("address-only ranges cannot be mapped to archive entries");
    }
    if !summary.ranges_complete {
        summary.mapping_blockers.push("the collector reported dropped events; this profile is incomplete");
    }
    if summary.fingerprinted_sources != summary.sources || summary.title_relative_sources != summary.sources {
        summary.mapping_blockers.push("one or more sources lack a title-relative path, size, or SHA-256 fingerprint");
    }
    summary
        .mapping_blockers
        .push("no local archive was supplied and independently verified against the profile's source identity");
    Ok(summary)
}

fn source_identity_quality(summary: &Summary) -> &'static str {
    if summary.sources == 0 {
        "no_sources"
    } else if summary.fingerprinted_sources == summary.sources
        && summary.title_relative_sources == summary.sources
    {
        "fingerprints_present_but_unverified"
    } else if summary.fingerprinted_sources == 0 {
        "missing_fingerprints"
    } else {
        "partial_fingerprints"
    }
}

fn safe_relative_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.contains(':')
        || path.contains('\0')
    {
        return false;
    }
    path.split(['/', '\\']).all(|part| !part.is_empty() && part != "." && part != "..")
}

fn object<'a>(value: &'a Value, name: &str) -> Result<&'a serde_json::Map<String, Value>> {
    value.as_object().with_context(|| format!("{name} must be an object"))
}

fn required<'a>(object: &'a serde_json::Map<String, Value>, key: &str, parent: &str) -> Result<&'a Value> {
    object.get(key).with_context(|| format!("{parent}.{key} is required"))
}

fn string<'a>(object: &'a serde_json::Map<String, Value>, key: &str, parent: &str) -> Result<&'a str> {
    required(object, key, parent)?.as_str().with_context(|| format!("{parent}.{key} must be a string"))
}

fn number(object: &serde_json::Map<String, Value>, key: &str, parent: &str) -> Result<u64> {
    required(object, key, parent)?.as_u64().with_context(|| format!("{parent}.{key} must be an unsigned integer"))
}

fn nullable_string(object: &serde_json::Map<String, Value>, key: &str, parent: &str) -> Result<()> {
    let value = required(object, key, parent)?;
    ensure!(
        value.is_null() || value.as_str().is_some(),
        "{parent}.{key} must be a string or null"
    );
    Ok(())
}

fn optional_u64(object: &serde_json::Map<String, Value>, key: &str, parent: &str) -> Result<Option<u64>> {
    let value = required(object, key, parent)?;
    if value.is_null() {
        Ok(None)
    } else {
        value.as_u64().map(Some).with_context(|| format!("{parent}.{key} must be an unsigned integer or null"))
    }
}

fn checked_add(left: u64, right: u64, name: &str) -> Result<u64> {
    left.checked_add(right).with_context(|| format!("{name} overflow"))
}

fn ensure_range_fits(offset: u64, extent: u64, name: &str) -> Result<()> {
    ensure!(offset.checked_add(extent).is_some(), "{name} offset + extent overflows u64");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn profile() -> Value {
        json!({
            "format": "repack.upload/access-profile",
            "format_version": 1,
            "producer": {
                "name": "OpenEra",
                "revision": null,
                "instrumentation": "directstorage-source-v1"
            },
            "run": {
                "started_at": null,
                "ended_at": null,
                "game_build": null,
                "workload_id": null,
                "cache_state": "unknown",
                "storage": {"medium": "unknown", "device": null, "filesystem": null},
                "host": {"os": "Windows", "architecture": "x86_64"}
            },
            "coverage": {
                "event_sources": ["directstorage_file_source", "directstorage_explicit_memory_source"],
                "cpu_loads": "not_observed",
                "gpu_shader_loads": "not_observed",
                "ordinary_file_io": "not_observed",
                "sampling": "unsampled",
                "ranges_complete": true,
                "range_count": 3,
                "omitted_range_count": 0,
                "dropped_event_count": 0,
                "duration_semantics": "source_operation_time_inclusive_per_touched_bucket"
            },
            "sources": [{
                "source_id": "s0",
                "path": "data.rpf",
                "path_scope": "title_relative",
                "size_bytes": null,
                "sha256": null
            }],
            "ranges": [
                {
                    "source_id": "s0",
                    "precision": "exact",
                    "offset_bytes": 65536,
                    "bin_size_bytes": 65536,
                    "file_requests": 3,
                    "file_bytes": 98304,
                    "memory_requests": 2,
                    "memory_bytes": 65536,
                    "duration_ns": 1200000
                },
                {
                    "source_id": "s0",
                    "precision": "source_span",
                    "offset_bytes": 262144,
                    "extent_bytes": 32768,
                    "file_requests": 0,
                    "file_bytes": 0,
                    "memory_requests": 1,
                    "memory_bytes": 8192,
                    "duration_ns": 140000
                },
                {
                    "source_id": null,
                    "precision": "address_only",
                    "offset_bytes": null,
                    "extent_bytes": 4096,
                    "file_requests": 0,
                    "file_bytes": 0,
                    "memory_requests": 1,
                    "memory_bytes": 4096,
                    "duration_ns": 9000
                }
            ],
            "totals": {
                "file_requests": 3,
                "file_bytes": 98304,
                "memory_requests": 4,
                "memory_bytes": 77824,
                "unattributed_memory_requests": 1,
                "dropped_event_count": 0
            }
        })
    }

    #[test]
    fn accepts_v1_and_keeps_mapping_disabled_without_fingerprints() {
        let summary = validate(&profile()).unwrap();
        assert_eq!(summary.producer, "OpenEra");
        assert_eq!(summary.exact_ranges, 1);
        assert_eq!(summary.source_span_ranges, 1);
        assert_eq!(summary.address_only_ranges, 1);
        assert_eq!(summary.memory_bytes, 77_824);
        assert_eq!(summary.fingerprinted_sources, 0);
        assert_eq!(source_identity_quality(&summary), "missing_fingerprints");
        assert!(summary.mapping_blockers.iter().any(|item| item.contains("address-only")));
        assert!(!summary.mapping_blockers.is_empty());
    }

    #[test]
    fn rejects_missing_or_malformed_run_metadata() {
        let mut value = profile();
        value.as_object_mut().unwrap().remove("run");
        assert!(validate(&value).is_err());

        let mut value = profile();
        value["run"]["host"]["architecture"] = json!("aarch64");
        assert!(validate(&value).is_err());

        let mut value = profile();
        value["run"]["storage"]["medium"] = json!(false);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn rejects_ranges_without_observed_requests() {
        let mut value = profile();
        value["ranges"][1]["memory_requests"] = json!(0);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn accepts_bucket_request_counts_exceeding_run_totals() {
        let mut value = profile();
        value["ranges"][0]["file_requests"] = json!(4);
        value["ranges"][0]["memory_requests"] = json!(3);
        let summary = validate(&value).unwrap();
        assert_eq!(summary.file_requests, 3);
        assert_eq!(summary.memory_requests, 4);
    }

    #[test]
    fn accepts_multibucket_approximate_and_address_only_memory_counters() {
        let mut value = profile();
        // A source span and an address-only range each touch two 64 KiB buckets.
        // The v1 collector folds both bucket contributions into one full-extent row.
        value["ranges"][1]["extent_bytes"] = json!(131_072);
        value["ranges"][1]["memory_requests"] = json!(2);
        value["ranges"][1]["memory_bytes"] = json!(16_384);
        value["ranges"][2]["extent_bytes"] = json!(131_072);
        value["ranges"][2]["memory_requests"] = json!(2);
        value["ranges"][2]["memory_bytes"] = json!(8_192);

        let summary = validate(&value).unwrap();
        assert_eq!(summary.memory_requests, 4);
        assert_eq!(summary.unattributed_memory_requests, 1);
        assert_eq!(summary.source_span_ranges, 1);
        assert_eq!(summary.address_only_ranges, 1);
    }

    #[test]
    fn rejects_exact_memory_bytes_above_run_total() {
        let mut value = profile();
        value["totals"]["memory_bytes"] = json!(65_535);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn accepts_incomplete_profiles_with_dropped_range_events() {
        let mut value = profile();
        value["coverage"]["dropped_event_count"] = json!(1);
        value["coverage"]["ranges_complete"] = json!(false);
        value["totals"]["dropped_event_count"] = json!(1);
        value["totals"]["file_bytes"] = json!(100_000);
        value["totals"]["file_requests"] = json!(4);
        let summary = validate(&value).unwrap();
        assert!(!summary.ranges_complete);
        assert!(summary.mapping_blockers.iter().any(|item| item.contains("incomplete")));
    }

    #[test]
    fn complete_source_fingerprint_still_does_not_claim_mapping() {
        let mut value = profile();
        value["sources"][0]["size_bytes"] = json!(1234);
        value["sources"][0]["sha256"] = json!("a".repeat(64));
        let summary = validate(&value).unwrap();
        assert_eq!(summary.fingerprinted_sources, 1);
        assert_eq!(source_identity_quality(&summary), "fingerprints_present_but_unverified");
        assert!(summary.mapping_blockers.iter().any(|item| item.contains("no local archive")));
    }

    #[test]
    fn rejects_unsupported_version_and_inconsistent_range_count() {
        let mut value = profile();
        value["format_version"] = json!(2);
        assert!(validate(&value).is_err());

        let mut value = profile();
        value["coverage"]["range_count"] = json!(2);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        for bad in ["../secret.rpf", "data/../../secret.rpf", "C:\\Games\\data.rpf", "\\\\server\\share.rpf"] {
            let mut value = profile();
            value["sources"][0]["path"] = json!(bad);
            assert!(validate(&value).is_err(), "accepted unsafe path {bad}");
        }
    }

    #[test]
    fn rejects_inconsistent_completeness_and_process_address_leaks() {
        let mut value = profile();
        value["coverage"]["dropped_event_count"] = json!(1);
        assert!(validate(&value).is_err());

        let mut value = profile();
        value["ranges"][2]["process_address"] = json!(0x7abc_u64);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn rejects_file_byte_total_mismatch_for_complete_profiles() {
        let mut value = profile();
        value["totals"]["file_bytes"] = json!(98_303);
        assert!(validate(&value).is_err());
    }

    #[test]
    fn rejects_exact_and_source_span_ranges_that_overflow_u64() {
        let mut value = profile();
        value["ranges"][0]["offset_bytes"] = json!(u64::MAX - (EXACT_BIN_BYTES - 1));
        assert!(validate(&value).is_err(), "an exact 64 KiB interval must not wrap");

        let mut value = profile();
        value["ranges"][1]["offset_bytes"] = json!(u64::MAX - 4095);
        value["ranges"][1]["extent_bytes"] = json!(4096);
        assert!(validate(&value).is_err(), "a source span must not wrap");
    }

    #[test]
    fn rejects_range_request_byte_counter_mismatches() {
        let mut value = profile();
        value["ranges"][0]["file_requests"] = json!(0);
        assert!(validate(&value).is_err(), "file bytes without file requests");

        let mut value = profile();
        value["ranges"][0]["memory_requests"] = json!(0);
        assert!(validate(&value).is_err(), "memory bytes without memory requests");

        let mut value = profile();
        value["ranges"][0]["file_bytes"] = json!(0);
        assert!(validate(&value).is_err(), "file requests without file bytes");

        let mut value = profile();
        value["ranges"][0]["memory_bytes"] = json!(0);
        assert!(validate(&value).is_err(), "memory requests without memory bytes");
    }

    #[test]
    fn rejects_inconsistent_run_level_request_byte_totals_even_when_incomplete() {
        for (request_key, byte_key) in [
            ("file_requests", "file_bytes"),
            ("memory_requests", "memory_bytes"),
        ] {
            let mut value = profile();
            value["ranges"] = json!([]);
            value["coverage"]["range_count"] = json!(0);
            value["coverage"]["ranges_complete"] = json!(false);
            value["coverage"]["dropped_event_count"] = json!(1);
            value["totals"]["dropped_event_count"] = json!(1);
            value["totals"][request_key] = json!(1);
            value["totals"][byte_key] = json!(0);
            assert!(validate(&value).is_err(), "{request_key} without {byte_key}");
        }
    }
}
