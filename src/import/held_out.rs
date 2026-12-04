//! A held-out set written after the second review's fixes landed and never used to tune
//! them: run once, reported honestly in the hand-off even where imperfect.
use super::{Format, detect};

struct Case {
    text: &'static str,
    /// None for ordinary writing (Text, Prose or Url all acceptable).
    expect: Option<Format>,
    category: &'static str,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            text: "Hey, quick one: can you resend the PDF from yesterday? My inbox ate it somehow.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The dentist moved my appointment to next Thursday at 2, so I'll need to leave work early that day.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Thanks so much for the ride home last night, really saved me after the trains stopped running.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Our flight got cancelled, so we're stuck here until tomorrow morning. Will keep you posted.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Can you believe it snowed in April? The kids were thrilled, built a tiny snowman before it melted.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "I think we should repaint the fence this summer before it starts peeling any further.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "She's taking a pottery class on weekends now, says it's the most relaxing thing she's done in years.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The new neighbor seems nice, introduced himself with a plate of cookies on Sunday.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Could you water my plants while I'm away? The key's under the mat, same as always.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "We finally fixed the leaky faucet ourselves, turns out it just needed a new washer.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Grandpa's heading in for a minor procedure next week, nothing serious, just routine.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The bakery down the street started selling sourdough on weekends, it's incredible.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "I booked the cabin for the long weekend, hope the weather cooperates this time.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Can we push our call to four instead of three? Something came up at work.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The library extended its hours for exam season, open until midnight now.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "I lost my gloves somewhere between the station and the office, really annoying in this cold.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Our book club picked a mystery novel this month, should be a nice change of pace.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The landlord is finally replacing the old windows, should help with the drafts.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Can you grab some bandages on your way home? Cut my finger chopping onions.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "We're thinking of adopting a cat from the shelter this weekend, any advice?",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "The gym added a new spin class on Tuesdays, might give it a try next week.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Hej, mali upit: možeš li mi ponovno poslati PDF od jučer? Nestao mi je iz inboxa.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Stomatolog mi je pomaknuo termin na sljedeći četvrtak u dva, pa ću morati ranije s posla.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Hvala puno na prijevozu sinoć, stvarno si me spasio kad su vlakovi stali voziti.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Let nam je otkazan, pa smo zapeli ovdje do sutra ujutro. Javit ću kako ide.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Možeš li zalijevati moje biljke dok sam na putu? Ključ je ispod otirača, kao i uvijek.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Konačno smo sami popravili slavinu, ispalo je da je trebala samo nova brtva.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Djed ide na manji zahvat sljedeći tjedan, ništa ozbiljno, samo rutinska stvar.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Pekara niz ulicu počela je prodavati kiseli kruh vikendom, nevjerojatan je.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Rezervirala sam vikendicu za produženi vikend, nadam se da će vrijeme biti dobro ovaj put.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "Možemo li pomaknuti poziv na četiri umjesto tri? Nešto mi je iskrsnulo na poslu.",
            expect: None,
            category: "ordinary",
        },
        Case {
            text: "flowchart TD\nStart([Start])-->Check{Valid?}\nCheck-->|yes|Process[Process order]\nCheck-->|no|Reject[Reject]\nProcess-->End([Done])",
            expect: Some(Format::Mermaid),
            category: "mermaid-flowchart",
        },
        Case {
            text: "erDiagram\nCUSTOMER ||--o{ ORDER : places\nORDER ||--|{ LINE_ITEM : contains\nPRODUCT ||--o{ LINE_ITEM : appears_in",
            expect: Some(Format::Mermaid),
            category: "mermaid-er",
        },
        Case {
            text: "CREATE TABLE employees (\n  id SERIAL PRIMARY KEY,\n  name VARCHAR(100) NOT NULL,\n  manager_id INT REFERENCES employees(id)\n);",
            expect: Some(Format::Sql),
            category: "sql-schema",
        },
        Case {
            text: "services:\n  redis:\n    image: redis:7\n    ports:\n      - '6379:6379'\n  worker:\n    build: ./worker\n    depends_on:\n      - redis",
            expect: Some(Format::Compose),
            category: "compose",
        },
        Case {
            text: "openapi: 3.1.0\ninfo:\n  title: Billing API\n  version: '2.0'\npaths:\n  /invoices:\n    get:\n      tags: [Invoices]\n      summary: List invoices\n    post:\n      tags: [Invoices]\n      summary: Create invoice",
            expect: Some(Format::OpenApi),
            category: "openapi",
        },
        Case {
            text: "| Region | Revenue | Growth |\n|--------|--------:|-------:|\n| EU | 1.2M | 8% |\n| US | 3.4M | 12% |\n| APAC | 0.9M | 20% |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Case {
            text: "sku,description,stock,reorder\nA1,\"Widget, Blue\",120,50\nA2,\"Widget, Red\",0,50",
            expect: Some(Format::Table),
            category: "csv",
        },
        Case {
            text: "resource \"aws_dynamodb_table\" \"sessions\" {\n  name         = \"sessions\"\n  billing_mode = \"PAY_PER_REQUEST\"\n  hash_key     = \"id\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Case {
            text: "FROM alpine:3.19\nRUN apk add --no-cache curl\nCOPY entrypoint.sh /entrypoint.sh\nENTRYPOINT [\"/entrypoint.sh\"]",
            expect: Some(Format::Code),
            category: "dockerfile",
        },
        Case {
            text: "Traceback (most recent call last):\n  File \"migrate.py\", line 5, in <module>\n    run_migration()\n  File \"migrate.py\", line 2, in run_migration\n    conn.execute(sql)\nsqlite3.OperationalError: no such table: users",
            expect: Some(Format::Code),
            category: "traceback",
        },
        Case {
            text: "fn parse(input: &str) -> Result<Vec<Token>, String> {\n    let mut tokens = Vec::new();\n    for word in input.split_whitespace() {\n        tokens.push(Token::new(word));\n    }\n    Ok(tokens)\n}",
            expect: Some(Format::Code),
            category: "code-rust",
        },
        Case {
            text: "public class Inventory {\n    public static void main(String[] args) {\n        System.out.println(\"Stock check\");\n    }\n}",
            expect: Some(Format::Code),
            category: "code-java",
        },
        Case {
            text: "def total(items):\n    return sum(i.price * i.qty for i in items)\n\nif __name__ == '__main__':\n    print(total(load_items()))",
            expect: Some(Format::Code),
            category: "code-python",
        },
        Case {
            text: "The mobile app authenticates against the identity service, which issues a signed token; the API gateway validates that token before forwarding requests to the orders service, which writes to a Postgres cluster and emits events to a Kafka topic.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Case {
            text: "The ingestion service reads files from an S3 bucket, pushes metadata to a queue, and a fleet of workers consumes the queue to populate the search index.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Case {
            text: "https://docs.example.com/guides/getting-started",
            expect: Some(Format::Url),
            category: "url",
        },
        Case {
            text: "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 120 60\"><rect x=\"10\" y=\"10\" width=\"40\" height=\"30\"/><circle cx=\"90\" cy=\"25\" r=\"15\"/></svg>",
            expect: Some(Format::Svg),
            category: "svg",
        },
        Case {
            text: "sequenceDiagram\nparticipant U as User\nparticipant S as Server\nU->>S: POST /login\nS-->>U: 200 token",
            expect: Some(Format::Mermaid),
            category: "mermaid-sequence",
        },
        Case {
            text: "classDiagram\nclass Vehicle\nclass Car\nclass Truck\nVehicle <|-- Car\nVehicle <|-- Truck",
            expect: Some(Format::Mermaid),
            category: "mermaid-class",
        },
        Case {
            text: "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> Idle : stop\nRunning --> [*] : shutdown",
            expect: Some(Format::Mermaid),
            category: "mermaid-state",
        },
        Case {
            text: "ALTER TABLE invoices ADD COLUMN paid_at TIMESTAMP;\nALTER TABLE invoices ADD CONSTRAINT fk_customer FOREIGN KEY (customer_id) REFERENCES customers(id);",
            expect: Some(Format::Sql),
            category: "sql-alter",
        },
        Case {
            text: "id	name	dept\n1	Ana	Ops\n2	Marko	Eng\n3	Petra	Ops",
            expect: Some(Format::Table),
            category: "tsv",
        },
        Case {
            text: "variable \"environment\" {\n  type    = string\n  default = \"staging\"\n}\n\nresource \"aws_instance\" \"app\" {\n  ami           = \"ami-123\"\n  instance_type = \"t3.small\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Case {
            text: "import React from 'react';\n\nexport default function App() {\n  return <div>Hello</div>;\n}",
            expect: Some(Format::Code),
            category: "code-jsx",
        },
        Case {
            text: "Here's the migration plan as a diagram:\n\n```mermaid\nflowchart LR\nOldDB-->Export-->Transform-->Import-->NewDB\n```\n\nWe'll run it in a maintenance window.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Case {
            text: "Napomena uz sastanak:\n\n```mermaid\nflowchart TD\nStart-->Review-->Approve-->Done\n```\n\nJavite ako nešto treba promijeniti.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose-hr",
        },
        Case {
            text: "status;service;owner\nhealthy;checkout;platform\ndegraded;search;data",
            expect: Some(Format::Table),
            category: "csv-semicolon",
        },
        Case {
            text: "name|region|tier\nacme|eu|gold\nglobex|us|silver",
            expect: Some(Format::Table),
            category: "csv-pipe",
        },
        Case {
            text: "swagger: '2.0'\ninfo:\n  title: Empty Service\n  version: '0.1'\npaths: {}",
            expect: Some(Format::OpenApi),
            category: "openapi-empty",
        },
        Case {
            text: "The checkout worker pulls jobs from a Redis queue, calls the payment provider over HTTPS, and on success publishes a confirmation event that the email service subscribes to.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Case {
            text: "| Name | Price |\n|:-----|------:|\n| Tea | 2.50 |\n| Coffee | 3.00 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
    ]
}

#[test]
fn held_out_result_is_reported_honestly() {
    let all = cases();
    assert!(all.len() >= 60, "held-out set has only {} cases", all.len());
    let ordinary: Vec<_> = all.iter().filter(|c| c.expect.is_none()).collect();
    let structured: Vec<_> = all.iter().filter(|c| c.expect.is_some()).collect();
    assert!(
        ordinary.len() * 2 >= all.len(),
        "held-out set should be at least half ordinary"
    );

    let mut ordinary_wrong = Vec::new();
    for c in &ordinary {
        let got = detect(c.text, Some(c.text))[0].format;
        if !matches!(got, Format::Text | Format::Prose | Format::Url) {
            ordinary_wrong.push((c.text, got));
        }
    }
    let mut structured_wrong = Vec::new();
    for c in &structured {
        let want = c.expect.unwrap();
        let got = detect(c.text, Some(c.text))[0].format;
        if got != want {
            structured_wrong.push((c.category, c.text, want, got));
        }
    }
    for (text, got) in &ordinary_wrong {
        eprintln!("HELD-OUT ordinary false positive: {got:?}: {text:?}");
    }
    for (cat, text, want, got) in &structured_wrong {
        eprintln!("HELD-OUT structured miss [{cat}]: wanted {want:?} got {got:?}: {text:?}");
    }
    let fp_rate = ordinary_wrong.len() as f64 / ordinary.len() as f64;
    let recall = (structured.len() - structured_wrong.len()) as f64 / structured.len() as f64;
    eprintln!(
        "held-out: {} cases ({} ordinary, {} structured); ordinary false positives {}/{} ({:.1}%); structured recall {}/{} ({:.1}%)",
        all.len(),
        ordinary.len(),
        structured.len(),
        ordinary_wrong.len(),
        ordinary.len(),
        fp_rate * 100.0,
        structured.len() - structured_wrong.len(),
        structured.len(),
        recall * 100.0,
    );
    // A sanity floor only: this set is never tuned against, so a real miss is expected
    // sometimes. These bounds catch a gross regression, not an imperfect score.
    assert!(
        fp_rate <= 0.3,
        "ordinary false positive rate {:.1}% is far too high",
        fp_rate * 100.0
    );
    assert!(
        recall >= 0.6,
        "structured recall {:.1}% is far too low",
        recall * 100.0
    );
}
