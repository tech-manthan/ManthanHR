//! Built-in skill dictionary. Each entry is a canonical skill name and the
//! other ways people write it. Matching is case-insensitive and whole-word.
//! HR can add their own skills in Settings (stored as `custom_skills`).

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub const SKILLS: &[(&str, &[&str])] = &[
    // Programming languages
    ("python", &["python3"]),
    ("java", &["core java", "java8", "java 8", "j2ee"]),
    ("javascript", &["js", "ecmascript", "es6"]),
    ("typescript", &[]),
    ("c++", &["cpp", "c plus plus"]),
    ("c#", &["csharp", "c sharp"]),
    ("c", &["c language", "c programming"]),
    ("go", &["golang"]),
    ("rust", &["rustlang"]),
    ("ruby", &[]),
    ("php", &[]),
    ("kotlin", &[]),
    ("swift", &[]),
    ("scala", &[]),
    ("r", &["r programming", "rstudio"]),
    ("matlab", &[]),
    ("perl", &[]),
    ("dart", &[]),
    ("bash", &["shell scripting", "shell script", "unix shell"]),
    ("powershell", &[]),
    ("sql", &["t-sql", "pl/sql", "plsql", "tsql"]),
    ("vba", &[]),
    ("solidity", &[]),
    // Web / frontend
    ("html", &["html5"]),
    ("css", &["css3", "scss", "sass"]),
    ("react", &["reactjs", "react.js"]),
    ("react native", &[]),
    ("angular", &["angularjs", "angular.js"]),
    ("vue", &["vuejs", "vue.js"]),
    ("next.js", &["nextjs"]),
    ("svelte", &[]),
    ("jquery", &[]),
    ("redux", &[]),
    ("tailwind", &["tailwindcss", "tailwind css"]),
    ("bootstrap", &[]),
    ("flutter", &[]),
    ("webpack", &[]),
    ("figma", &[]),
    // Backend / frameworks
    ("node.js", &["nodejs", "node js", "node"]),
    ("express", &["express.js", "expressjs"]),
    ("django", &[]),
    ("flask", &[]),
    ("fastapi", &[]),
    ("spring boot", &["springboot", "spring"]),
    ("hibernate", &[]),
    (".net", &["dotnet", "asp.net", ".net core", "dot net"]),
    ("laravel", &[]),
    ("ruby on rails", &["rails", "ror"]),
    ("graphql", &[]),
    ("rest api", &["restful", "rest apis", "restful api"]),
    ("microservices", &["micro services", "microservice"]),
    ("grpc", &[]),
    ("tauri", &[]),
    // Data / databases
    ("mysql", &[]),
    ("postgresql", &["postgres", "psql"]),
    ("mongodb", &["mongo"]),
    ("redis", &[]),
    ("oracle", &["oracle db"]),
    ("sql server", &["mssql", "ms sql"]),
    ("sqlite", &[]),
    ("elasticsearch", &["elastic search", "elk"]),
    ("cassandra", &[]),
    ("dynamodb", &[]),
    ("snowflake", &[]),
    ("bigquery", &[]),
    ("kafka", &["apache kafka"]),
    ("spark", &["apache spark", "pyspark"]),
    ("hadoop", &["hdfs"]),
    ("airflow", &["apache airflow"]),
    ("etl", &["elt"]),
    ("data warehousing", &["data warehouse"]),
    ("pandas", &[]),
    ("numpy", &[]),
    ("excel", &["ms excel", "microsoft excel", "advanced excel"]),
    ("power bi", &["powerbi"]),
    ("tableau", &[]),
    ("looker", &[]),
    ("data analysis", &["data analytics", "analytics"]),
    ("statistics", &["statistical analysis"]),
    // AI / ML
    ("machine learning", &["ml"]),
    ("deep learning", &["dl"]),
    ("nlp", &["natural language processing"]),
    ("computer vision", &["opencv"]),
    ("tensorflow", &[]),
    ("pytorch", &["torch"]),
    ("scikit-learn", &["sklearn", "scikit learn"]),
    ("llm", &["large language models", "llms", "generative ai", "genai"]),
    // Cloud / DevOps
    ("aws", &["amazon web services", "ec2", "aws lambda"]),
    ("azure", &["microsoft azure"]),
    ("gcp", &["google cloud", "google cloud platform"]),
    ("docker", &["dockerfile"]),
    ("kubernetes", &["k8s", "eks", "aks", "gke"]),
    ("terraform", &[]),
    ("ansible", &[]),
    ("jenkins", &[]),
    ("ci/cd", &["cicd", "ci cd", "continuous integration"]),
    ("git", &["github", "gitlab", "bitbucket"]),
    ("linux", &["unix", "ubuntu", "centos"]),
    ("nginx", &[]),
    ("devops", &[]),
    ("sre", &["site reliability"]),
    ("prometheus", &[]),
    ("grafana", &[]),
    // Testing / QA
    ("selenium", &[]),
    ("cypress", &[]),
    ("jest", &[]),
    ("junit", &[]),
    ("manual testing", &[]),
    ("automation testing", &["test automation"]),
    ("api testing", &["postman"]),
    ("jmeter", &[]),
    // Mobile
    ("android", &[]),
    ("ios", &[]),
    // Security / networking
    ("cybersecurity", &["cyber security", "information security", "infosec"]),
    ("networking", &["tcp/ip", "ccna"]),
    ("penetration testing", &["pentesting", "vapt"]),
    // Enterprise tools
    ("sap", &["sap erp", "sap fico", "sap mm", "sap sd"]),
    ("salesforce", &["sfdc"]),
    ("servicenow", &[]),
    ("jira", &[]),
    ("confluence", &[]),
    ("tally", &["tally erp", "tally prime"]),
    ("quickbooks", &[]),
    ("zoho", &["zoho crm"]),
    ("hubspot", &[]),
    ("autocad", &["auto cad"]),
    ("solidworks", &[]),
    ("photoshop", &["adobe photoshop"]),
    ("illustrator", &["adobe illustrator"]),
    ("premiere pro", &["adobe premiere"]),
    ("after effects", &[]),
    ("canva", &[]),
    ("ms office", &["microsoft office", "ms word", "powerpoint"]),
    // Methods / product
    ("agile", &["scrum", "kanban"]),
    ("project management", &["pmp", "prince2"]),
    ("product management", &["product manager", "product roadmap"]),
    ("ui/ux", &["ux", "ui design", "user experience", "ux design"]),
    ("system design", &[]),
    ("data structures", &["dsa", "algorithms"]),
    ("oop", &["object oriented", "object-oriented programming"]),
    // Business / non-tech
    ("sales", &["business development", "b2b sales", "inside sales"]),
    ("lead generation", &[]),
    ("marketing", &[]),
    ("digital marketing", &["online marketing", "performance marketing"]),
    ("seo", &["search engine optimization"]),
    ("sem", &["google ads", "ppc"]),
    ("social media", &["social media marketing", "smm"]),
    ("content writing", &["copywriting", "content creation"]),
    ("crm", &[]),
    ("customer service", &["customer support", "client servicing"]),
    ("account management", &["key account management"]),
    ("negotiation", &[]),
    ("communication", &["communication skills", "verbal communication"]),
    ("leadership", &["team leadership", "people management", "team management"]),
    ("recruitment", &["talent acquisition", "recruiting"]),
    ("hr operations", &["hr generalist", "hrms", "hris"]),
    ("payroll", &[]),
    ("onboarding", &[]),
    ("employee relations", &[]),
    ("accounting", &["bookkeeping"]),
    ("gst", &["goods and services tax"]),
    ("taxation", &["income tax", "tds"]),
    ("auditing", &["audit", "internal audit"]),
    ("financial analysis", &["financial modelling", "financial modeling"]),
    ("budgeting", &["forecasting"]),
    ("supply chain", &["logistics", "procurement"]),
    ("inventory management", &[]),
    ("operations", &["operations management"]),
    ("quality assurance", &["qa", "quality control"]),
    ("six sigma", &["lean six sigma"]),
    ("teaching", &["tutoring"]),
    ("nursing", &[]),
    ("hindi", &[]),
    ("english", &[]),
];

static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    SKILLS
        .iter()
        .map(|(canon, aliases)| {
            let mut forms: Vec<&str> = vec![canon];
            forms.extend(aliases.iter());
            (*canon, build_pattern(&forms))
        })
        .collect()
});

/// Whole-word pattern that also works for names like "c++", ".net", "node.js".
pub fn build_pattern(forms: &[&str]) -> Regex {
    let alts: Vec<String> = forms
        .iter()
        .map(|f| regex::escape(&f.to_lowercase()))
        .collect();
    // A skill must not touch another letter/digit/+/# on either side.
    let pat = format!(r"(?:^|[^a-z0-9+#])(?:{})(?:$|[^a-z0-9+#])", alts.join("|"));
    Regex::new(&pat).expect("skill pattern")
}

/// Skills found in a piece of text, using the built-in list plus extra ones.
pub fn find_skills(text: &str, custom: &[String]) -> BTreeSet<String> {
    let lower = text.to_lowercase();
    let mut out = BTreeSet::new();
    for (canon, re) in PATTERNS.iter() {
        // Single letters ("c", "r") only count in a skills-style list, so a
        // stray "R" in "R. Sharma" does not register as a skill.
        if canon.len() == 1 && !single_letter_skill(&lower, canon) {
            continue;
        }
        if re.is_match(&lower) {
            out.insert(canon.to_string());
        }
    }
    for c in custom {
        let c = c.trim().to_lowercase();
        if c.is_empty() {
            continue;
        }
        if build_pattern(&[&c]).is_match(&lower) {
            out.insert(c);
        }
    }
    out
}

fn single_letter_skill(lower: &str, letter: &str) -> bool {
    let re = Regex::new(&format!(
        r"(?:^|[,|/:;•·]\s*){}\s*(?:$|[,|/;•·\n])",
        regex::escape(letter)
    ))
    .unwrap();
    re.is_match(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tricky_names() {
        let s = find_skills(
            "Skills: C++, C#, .NET Core, Node.js, ReactJS and Postgres. Worked with k8s.",
            &[],
        );
        for k in ["c++", "c#", ".net", "node.js", "react", "postgresql", "kubernetes"] {
            assert!(s.contains(k), "missing {k} in {s:?}");
        }
    }

    #[test]
    fn no_false_single_letters() {
        let s = find_skills("Ravi R. Sharma worked at a C-level firm", &[]);
        assert!(!s.contains("r"));
        let s = find_skills("Languages: Python, R, SQL", &[]);
        assert!(s.contains("r"));
    }

    #[test]
    fn custom_skills() {
        let s = find_skills("Experience with Zerodha Kite API", &["kite api".into()]);
        assert!(s.contains("kite api"));
    }
}
