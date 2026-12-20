use shared_architecture_domain::identity::host;

pub struct Identity {
    pub name: String,
    pub display: String,
    pub env: String,
    pub c_prefix: String,
    pub package: String,
    pub pascal: String,
    pub hosts: [String; 2],
}

impl Identity {
    pub fn from_fields(field: impl Fn(&str) -> String) -> Option<Self> {
        let name = field("name");
        let display = field("display_name");
        let env = field("env_prefix");
        let c_prefix = field("c_prefix");
        if [&name, &display, &env, &c_prefix]
            .iter()
            .any(|s| s.is_empty())
        {
            return None;
        }
        let mut pascal = String::new();
        for part in name.split(['_', '-']) {
            let mut chars = part.chars();
            if let Some(c) = chars.next() {
                pascal.push(c.to_ascii_uppercase());
                pascal.push_str(chars.as_str());
            }
        }
        let hosts =
            ["base_url_production", "base_url_staging"].map(|key| host(&field(key)).to_owned());
        Some(Self {
            name,
            display,
            env,
            c_prefix,
            pascal,
            hosts,
            package: field("kotlin_base_package"),
        })
    }

    /// Report in field order. An ASCII case variation contributes no second hit.
    pub fn values(&self) -> Vec<String> {
        let mut values = Vec::new();
        for field in [
            &self.name,
            &self.display,
            &self.env,
            &self.c_prefix,
            &self.hosts[0],
            &self.hosts[1],
        ] {
            for value in field.lines().filter(|s| !s.trim().is_empty()) {
                let key = value.to_ascii_lowercase();
                if !values.contains(&key) {
                    values.push(key);
                }
            }
        }
        values
    }
}
