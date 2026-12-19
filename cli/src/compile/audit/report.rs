use super::*;

#[derive(Default)]
pub(super) struct Report {
    pub(super) findings: Vec<Value>,
    pub(super) tasks: Vec<Value>,
}

impl Report {
    pub(super) fn add(
        &mut self,
        category: &str,
        severity: &str,
        code: &str,
        path: &str,
        line: u64,
        message: &str,
    ) {
        self.findings.push(json!({"category":category,"severity":severity,"code":code,"path":path,"line":line.max(1),"message":message}));
    }

    pub(super) fn finish(mut self, graph: &ArchGraph, scope: &str, plan: Value) -> Value {
        self.findings.sort_by(|a, b| {
            for key in ["path", "category", "code", "message"] {
                let order = a[key].as_str().cmp(&b[key].as_str());
                if !order.is_eq() {
                    return order;
                }
            }
            a["line"].as_u64().cmp(&b["line"].as_u64())
        });
        self.findings.dedup();
        let mut severity = json!({"error":0,"warning":0,"info":0});
        let mut category =
            json!({"structural":0,"contract":0,"override":0,"documentation":0,"stack-upgrade":0});
        for f in &self.findings {
            for (counts, key) in [(&mut severity, "severity"), (&mut category, "category")] {
                let count = &mut counts[f[key].as_str().unwrap()];
                *count = json!(count.as_u64().unwrap() + 1);
            }
        }
        json!({"scope":scope,"status":if self.findings.is_empty() {"clean"} else {"drift"},
            "summary":{"total":self.findings.len(),"by_severity":severity,"by_category":category},
            "findings":self.findings,"migration_tasks":self.tasks,"snapshot_id":graph.snapshot_id,
            "contract_fingerprint":graph.contract_fingerprint,"change_plan":plan})
    }
}
