//! Round five: thirty fresh clipboard samples, written before any detection change in this round,
//! never used to tune it. Ordinary writing (English and Croatian) must stay Text, Prose or Url;
//! structured pastes must come back as their format.
use super::{Format, detect};

struct Case {
    text: &'static str,
    /// None for ordinary writing.
    expect: Option<Format>,
    category: &'static str,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            text: "Hi all, the release is moved to Friday because QA found two login bugs. I'll update the calendar invite tonight.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Could you check whether the warranty covers the screen? The receipt is in the blue folder on the shelf above the printer.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "So yeah, I finally finished the book you lent me. The ending was a bit rushed but I loved the middle section with the lighthouse.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Reminder: the water will be off on Saturday between 8 and 12 for maintenance. Please store some water beforehand.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Subject: Quick question about the budget\n\nHi Sam, when you have a minute could you tell me whether the travel line includes the hotel? Thanks!",
            expect: None,
            category: "ordinary-en-email",
        },
        Case {
            text: "Dinner was great, thank you both. Next time it's on me, and I'm not taking no for an answer this time.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Notes from the call: we agreed to keep the old pricing for existing customers, and revisit the new tiers in March.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Lorem aside, the store opens at nine on weekdays: coffee, bread, and the good jam is back in stock.",
            expect: None,
            category: "ordinary-en",
        },
        Case {
            text: "Pozdrav Ana, hvala na poruci. Vidimo se sutra u deset kod kafića na Trgu, pa onda idemo zajedno do ureda.",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Jesi li stigao do kuće? Javi mi kad budeš na mjestu, da znam jesam li ostavila kišobran u tvom autu.",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Sastanak je pomaknut na petak zbog kvara na projektoru. Molim vas da ponesete svoje prijenosnike i bilješke.",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Dragi Marko, zahvaljujemo na prijavi. Naš tim će pregledati dokumente i javiti vam se u roku od dva tjedna.",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Mama kaže da dođemo na ručak u nedjelju, ali ako pada kiša ostajemo kod kuće i gledamo film, što kažeš?",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Kupi mlijeko, kruh i onu dobru kavu s kardamomom, a ako nema, uzmi bilo koju tamno pečenu. Hvala!",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "Zadnji vlak za Split polazi u 23:15 pa se nadam da ćemo stići na vrijeme, inače ćemo morati spavati u Zagrebu.",
            expect: None,
            category: "ordinary-hr",
        },
        Case {
            text: "def load_config(path):\n    with open(path) as f:\n        data = yaml.safe_load(f)\n    if not data:\n        raise ValueError('empty config')\n    return data",
            expect: Some(Format::Code),
            category: "code-python",
        },
        Case {
            text: "const total = items.reduce((sum, item) => {\n  return sum + item.price * item.qty;\n}, 0);\nconsole.log(`Total: ${total}`);",
            expect: Some(Format::Code),
            category: "code-js",
        },
        Case {
            text: "func handler(w http.ResponseWriter, r *http.Request) {\n\tid := r.URL.Query().Get(\"id\")\n\tif id == \"\" {\n\t\thttp.Error(w, \"missing id\", 400)\n\t\treturn\n\t}\n}",
            expect: Some(Format::Code),
            category: "code-go",
        },
        Case {
            text: "#include <stdio.h>\n\nint main(void) {\n    int n = 0;\n    for (int i = 0; i < 10; i++) n += i;\n    printf(\"%d\\n\", n);\n    return 0;\n}",
            expect: Some(Format::Code),
            category: "code-c",
        },
        Case {
            text: "Name,Department,Start date,Salary\nAna Kovač,Sales,2021-03-01,52000\nMarko Horvat,Support,2019-11-15,48500\nIvana Perić,Finance,2023-06-01,61000",
            expect: Some(Format::Table),
            category: "table-csv",
        },
        Case {
            text: "| City | Population | Founded |\n| --- | ---: | :---: |\n| Zagreb | 806000 | 1094 |\n| Split | 160000 | 304 |\n| Rijeka | 108000 | 1excess |",
            expect: Some(Format::Table),
            category: "table-markdown",
        },
        Case {
            text: "CREATE TABLE orders (\n  id SERIAL PRIMARY KEY,\n  customer_id INT NOT NULL REFERENCES customers(id),\n  total NUMERIC(10,2) NOT NULL,\n  created_at TIMESTAMP DEFAULT now()\n);",
            expect: Some(Format::Sql),
            category: "sql-ddl",
        },
        Case {
            text: "SELECT c.name, COUNT(o.id) AS orders\nFROM customers c\nLEFT JOIN orders o ON o.customer_id = c.id\nWHERE c.active = true\nGROUP BY c.name\nORDER BY orders DESC;",
            expect: Some(Format::Code),
            category: "sql-select",
        },
        Case {
            text: "INSERT INTO products (sku, name, price) VALUES\n  ('A-100', 'Mug', 9.50),\n  ('A-101', 'Kettle', 24.00);",
            expect: Some(Format::Code),
            category: "sql-insert",
        },
        Case {
            text: "pie title Pets adopted\n    \"Dogs\" : 386\n    \"Cats\" : 85\n    \"Rats\" : 15",
            expect: Some(Format::Mermaid),
            category: "mermaid-pie",
        },
        Case {
            text: "sequenceDiagram\n    participant U as User\n    participant A as API\n    U->>A: POST /login\n    A-->>U: 200 OK + token\n    U->>A: GET /orders\n    A-->>U: 3 orders",
            expect: Some(Format::Mermaid),
            category: "mermaid-sequence",
        },
        Case {
            text: "graph TD\n    A[Build] --> B{Tests pass?}\n    B -->|yes| C[Deploy]\n    B -->|no| D[Fix]\n    D --> A",
            expect: Some(Format::Mermaid),
            category: "mermaid-flow",
        },
        Case {
            text: "apiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: web\n  labels:\n    app: web\nspec:\n  replicas: 3\n  selector:\n    matchLabels:\n      app: web",
            expect: Some(Format::Code),
            category: "yaml-k8s",
        },
        Case {
            text: "name: CI\non:\n  push:\n    branches: [main]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: npm test",
            expect: Some(Format::Code),
            category: "yaml-actions",
        },
        Case {
            text: "server:\n  port: 8080\n  host: 0.0.0.0\ndatabase:\n  url: postgres://localhost/app\n  pool: 10\nlogging:\n  level: info",
            expect: Some(Format::Code),
            category: "yaml-config",
        },
    ]
}

#[test]
fn round_five_samples() {
    let all = cases();
    assert_eq!(all.len(), 30);
    let mut wrong = Vec::new();
    for c in &all {
        let got = detect(c.text, Some(c.text))[0].format;
        let ok = match c.expect {
            None => matches!(got, Format::Text | Format::Prose | Format::Url),
            Some(want) => got == want,
        };
        if !ok {
            eprintln!(
                "ROUND5 [{}] expected {:?} got {:?}: {:?}",
                c.category, c.expect, got, c.text
            );
            wrong.push(c.category);
        }
    }
    eprintln!("round five: {} of {} wrong", wrong.len(), all.len());
    assert!(
        wrong.is_empty(),
        "{} round-five samples wrong: {wrong:?}",
        wrong.len()
    );
}
