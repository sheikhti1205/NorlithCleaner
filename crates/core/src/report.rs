//! Versioned local export document for runs and history, serialized as CSV or JSON.
//!
//! Callers supply the rows, including their provenance labels; nothing here removes a label.
//! CSV follows RFC-4180: fields containing a comma, double quote, carriage return or line
//! feed are quoted, quotes are doubled, and rows end with CRLF. Both formats are UTF-8.
//!
//! Non-finite values are never written as numbers: CSV leaves the value cell blank and JSON
//! writes `null`, keeping the row and its provenance label in both.

use serde_json::{json, Number, Value};

/// The current report schema version.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// One exported measurement row.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportRow {
    pub timestamp_ms: u64,
    pub metric: String,
    pub value: f64,
    pub unit: String,
    pub provenance: String,
}

/// One complete local export.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportDocument {
    pub schema_version: u32,
    pub exported_at_ms: u64,
    pub range_label: String,
    pub rows: Vec<ReportRow>,
}

impl ReportDocument {
    /// Creates a document at the current schema version.
    pub fn new(exported_at_ms: u64, range_label: impl Into<String>, rows: Vec<ReportRow>) -> Self {
        Self {
            schema_version: REPORT_SCHEMA_VERSION,
            exported_at_ms,
            range_label: range_label.into(),
            rows,
        }
    }

    /// Renders the document as RFC-4180 CSV with a header row.
    ///
    /// The document metadata (schema version, export timestamp and range label) is
    /// repeated on every row so the CSV carries the same versioned header as JSON.
    pub fn to_csv(&self) -> String {
        let mut output = String::new();
        output.push_str(
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance\r\n",
        );

        for row in &self.rows {
            output.push_str(&self.schema_version.to_string());
            output.push(',');
            output.push_str(&self.exported_at_ms.to_string());
            output.push(',');
            push_csv_field(&mut output, &self.range_label);
            output.push(',');
            output.push_str(&row.timestamp_ms.to_string());
            output.push(',');
            push_csv_field(&mut output, &row.metric);
            output.push(',');
            if row.value.is_finite() {
                output.push_str(&row.value.to_string());
            }
            output.push(',');
            push_csv_field(&mut output, &row.unit);
            output.push(',');
            push_csv_field(&mut output, &row.provenance);
            output.push_str("\r\n");
        }

        output
    }

    /// Renders the document as pretty JSON. Key order is stable because the object is built
    /// through `serde_json::Value`.
    pub fn to_json(&self) -> String {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|row| {
                let value = if row.value.is_finite() {
                    Number::from_f64(row.value)
                        .map(Value::Number)
                        .unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                json!({
                    "timestamp_ms": row.timestamp_ms,
                    "metric": row.metric.clone(),
                    "value": value,
                    "unit": row.unit.clone(),
                    "provenance": row.provenance.clone(),
                })
            })
            .collect();

        let document = json!({
            "schema_version": self.schema_version,
            "exported_at_ms": self.exported_at_ms,
            "range_label": self.range_label.clone(),
            "rows": rows,
        });

        // A serde_json::Value always serializes to a string; the fallback only satisfies
        // the Result signature.
        match serde_json::to_string_pretty(&document) {
            Ok(text) => text,
            Err(_) => "{}".to_string(),
        }
    }
}

fn push_csv_field(output: &mut String, field: &str) {
    let needs_quotes = field.contains([',', '"', '\r', '\n']);
    if !needs_quotes {
        output.push_str(field);
        return;
    }

    output.push('"');
    for character in field.chars() {
        if character == '"' {
            output.push('"');
        }
        output.push(character);
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(timestamp_ms: u64, metric: &str, value: f64, unit: &str, provenance: &str) -> ReportRow {
        ReportRow {
            timestamp_ms,
            metric: metric.to_string(),
            value,
            unit: unit.to_string(),
            provenance: provenance.to_string(),
        }
    }

    #[test]
    fn csv_has_a_header_and_one_line_per_row() {
        let document = ReportDocument::new(
            5_000,
            "Last hour",
            vec![
                row(1_000, "cpu.total", 12.5, "%", "Live"),
                row(2_000, "memory.used", 4096.0, "MB", "History"),
            ],
        );

        let csv = document.to_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance"
        );
        assert_eq!(lines[1], "1,5000,Last hour,1000,cpu.total,12.5,%,Live");
        assert_eq!(
            lines[2],
            "1,5000,Last hour,2000,memory.used,4096,MB,History"
        );
    }

    #[test]
    fn csv_quotes_commas_quotes_and_newlines_rfc_4180_style() {
        let document =
            ReportDocument::new(0, "Quoted", vec![row(7, "a,b\"c\nd\re", 1.0, "%", "Live")]);

        assert_eq!(
            document.to_csv(),
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance\r\n1,0,Quoted,7,\"a,b\"\"c\nd\re\",1,%,Live\r\n"
        );
    }

    #[test]
    fn csv_leaves_non_finite_values_blank_and_keeps_provenance() {
        let document = ReportDocument::new(
            0,
            "Range",
            vec![
                row(1, "metric.a", f64::NAN, "%", "Live"),
                row(2, "metric.b", f64::INFINITY, "MB", "Estimate"),
                row(3, "metric.c", f64::NEG_INFINITY, "%", "Unavailable"),
            ],
        );

        assert_eq!(
            document.to_csv(),
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance\r\n1,0,Range,1,metric.a,,%,Live\r\n1,0,Range,2,metric.b,,MB,Estimate\r\n1,0,Range,3,metric.c,,%,Unavailable\r\n"
        );
    }

    #[test]
    fn csv_keeps_unicode_text() {
        let document = ReportDocument::new(
            9,
            "Dernières 24 h — 最近",
            vec![row(
                1,
                "Mémoire utilisée 内存",
                3.25,
                "%",
                "Estimate • 估计",
            )],
        );

        let csv = document.to_csv();
        assert!(csv.contains("Mémoire utilisée 内存"));
        assert!(csv.contains("Estimate • 估计"));
        assert!(csv.contains("schema_version,exported_at_ms,range_label"));
        assert!(csv.contains("1,9,Dernières 24 h — 最近,1"));
    }

    #[test]
    fn csv_quotes_the_range_label_when_it_contains_a_comma() {
        let document = ReportDocument::new(
            42,
            "Last hour, cleaned",
            vec![row(1, "cpu", 1.0, "%", "Live")],
        );

        assert_eq!(
            document.to_csv(),
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance\r\n1,42,\"Last hour, cleaned\",1,cpu,1,%,Live\r\n"
        );
    }

    #[test]
    fn json_carries_the_schema_version_and_parses_as_a_document() {
        let document = ReportDocument::new(
            1_700_000_000_000,
            "Last hour",
            vec![row(
                1_600_000_000_000,
                "memory.used.percent",
                42.5,
                "%",
                "Live",
            )],
        );
        assert_eq!(document.schema_version, REPORT_SCHEMA_VERSION);
        assert_eq!(REPORT_SCHEMA_VERSION, 1);

        let json = document.to_json();
        assert_eq!(json, document.to_json());
        let parsed: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["schema_version"].as_u64(), Some(1));
        assert_eq!(parsed["exported_at_ms"].as_u64(), Some(1_700_000_000_000));
        assert_eq!(parsed["range_label"].as_str(), Some("Last hour"));

        let rows = parsed["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["timestamp_ms"].as_u64(), Some(1_600_000_000_000));
        assert_eq!(rows[0]["metric"].as_str(), Some("memory.used.percent"));
        let value = rows[0]["value"].as_f64().unwrap();
        assert!((value - 42.5).abs() < 1e-9);
        assert_eq!(rows[0]["unit"].as_str(), Some("%"));
        assert_eq!(rows[0]["provenance"].as_str(), Some("Live"));
    }

    #[test]
    fn json_writes_null_for_non_finite_values_and_keeps_provenance() {
        let document = ReportDocument::new(
            0,
            "Range",
            vec![
                row(1, "metric.a", f64::NAN, "%", "Live"),
                row(2, "metric.b", f64::INFINITY, "MB", "Estimate"),
                row(3, "metric.c", f64::NEG_INFINITY, "%", "Unavailable"),
            ],
        );

        let json = document.to_json();
        let parsed: Value = serde_json::from_str(&json).unwrap();
        let rows = parsed["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert!(row["value"].is_null());
        }
        assert_eq!(rows[0]["provenance"].as_str(), Some("Live"));
        assert_eq!(rows[1]["provenance"].as_str(), Some("Estimate"));
        assert_eq!(rows[2]["provenance"].as_str(), Some("Unavailable"));
        assert!(!json.contains("NaN"));
        assert!(!json.contains("inf"));
    }

    #[test]
    fn json_keeps_unicode_text() {
        let document = ReportDocument::new(
            9,
            "Dernières 24 h — 最近",
            vec![row(
                1,
                "Mémoire utilisée 内存",
                3.25,
                "%",
                "Estimate • 估计",
            )],
        );

        let json = document.to_json();
        assert!(json.contains("Mémoire utilisée 内存"));
        assert!(json.contains("Dernières 24 h — 最近"));
        let parsed: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            parsed["rows"][0]["provenance"].as_str(),
            Some("Estimate • 估计")
        );
    }

    #[test]
    fn empty_document_still_exports_a_header_and_an_empty_row_list() {
        let document = ReportDocument::new(123, "Empty", Vec::new());

        assert_eq!(
            document.to_csv(),
            "schema_version,exported_at_ms,range_label,timestamp_ms,metric,value,unit,provenance\r\n"
        );

        let parsed: Value = serde_json::from_str(&document.to_json()).unwrap();
        assert_eq!(parsed["schema_version"].as_u64(), Some(1));
        assert_eq!(parsed["exported_at_ms"].as_u64(), Some(123));
        assert_eq!(parsed["range_label"].as_str(), Some("Empty"));
        assert!(parsed["rows"].as_array().unwrap().is_empty());
    }
}
