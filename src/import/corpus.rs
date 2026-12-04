//! A labelled corpus of realistic clipboard samples for detect(): half ordinary writing
//! (English and Croatian) that must stay Text, Prose or Url, half structured pastes that
//! must be found as a specific format. See import-probe.md for the cases this grew from.
use super::{Format, detect};

pub struct Sample {
    pub text: &'static str,
    /// None for ordinary text (Text, Prose or Url are all acceptable).
    pub expect: Option<Format>,
    pub category: &'static str,
}

pub fn samples() -> Vec<Sample> {
    vec![
        Sample {
            text: "Hi Ana,\n\nThanks for the file. Let's meet at 10:30, then call Marko.\n\nBest,\nK",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Hey, are we still on for dinner tonight? Let me know by 6, otherwise I'll just grab something on the way home.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Dear Mr. Petrovic,\n\nThank you for your application. We will review your documents and get back to you within two weeks.\n\nRegards,\nHR Team",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Meeting notes, Dec 2:\n- Review budget for Q1\n- Assign new intern to the front desk\n- Follow up with the landlord about the lease\n- Book the conference room for Thursday",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "John Doe\n221B Baker Street\nLondon, NW1 6XE\nUnited Kingdom",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Grandma's apple pie:\n1. Peel and slice six apples.\n2. Mix with sugar, cinnamon and a pinch of salt.\n3. Lay the pastry in the tin, add the filling, cover with the second sheet.\n4. Bake at 180C for 45 minutes, then let it cool before slicing.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Grocery list: milk, eggs, bread, butter, coffee, tomatoes, basil, parmesan, olive oil, dish soap",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The yoga class starts at nine and the instructor asked everyone to bring their own mat; please return the loaner mats to the front desk.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Customs told us the import duties on the shipment are higher than expected, so finance needs to approve the extra cost before we can release the goods.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Could you please select a date for the interview? Mornings work best for me, but I can also make Thursday afternoon.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The airline's return policy says you can change your flight once for free if you call within 24 hours of booking.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "I made a quick graph of our spending last month and honestly the takeaway dinners were the biggest line item.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Can you book a table for four at that new Italian place on Friday around eight?",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Her home state is pretty far from here, so she only visits her parents twice a year, usually around the holidays.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "We're hosting a small work function on Friday to celebrate the product launch; drinks and snacks will be provided.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The car's due for its yearly service next week, so I'll drop it off on Monday morning and pick it up after work.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Just a reminder that the library closes early on Sundays, so return your books before four if you want a refund on the late fee.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Our customer service line is open until nine tonight if you need help setting up the new router.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Please remember to water the plants while we're away, and the mail key is under the blue flowerpot by the door.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The plumber said the leak under the sink is fixed, but he'll come back Thursday to check the pressure once more.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Happy birthday! Hope you have a wonderful day, we'll bring the cake over around six if that works for everyone.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The train was delayed by twenty minutes, so I'll probably get to the office around half past nine.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Can you forward me last year's tax documents? I think the accountant needs them before the end of the month.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "We finally picked paint for the living room, it's a soft grey that should go well with the old wooden shelves.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The kids have a dentist appointment at four, can you pick them up from school a little early on Tuesday?",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "I left my umbrella at your place last night, no rush but if you see it, drop it off whenever you're passing by.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Note to self: renew the passport before the trip in March, the old one expires in April.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The neighbors are having a garage sale this weekend, they mentioned some old furniture and a decent bike.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "We should plan the garden this spring, maybe tomatoes and basil again since they did so well last year.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The package finally arrived, but one of the mugs broke in transit so I'm filing a claim with the courier.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Could you pick up some firewood on your way back? The evenings are getting cold and we're almost out.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "I signed up for a pottery class on Tuesdays, it's a nice way to unwind after a long day at work.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Let's split the bill from brunch, I think it comes out to about twenty each including the tip.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The landlord finally agreed to fix the heater, the repair guy should come by sometime this week.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Can you return the ladder to the Johnsons? We borrowed it over a month ago and completely forgot.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "The choir has its Christmas service on the twentieth this year, starting at seven in the evening.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "I think the function room at the hotel is already booked for the wedding, so we need a backup venue.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "She's studying for her French class exam all weekend, so let's keep the house quiet on Saturday.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "We need to select a new supplier for the office coffee, the current one keeps running out of beans.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "My flight got rebooked for Thursday morning instead, so I'll return the rental car a day later than planned.",
            expect: None,
            category: "ordinary-en",
        },
        Sample {
            text: "Bok Ana,\n\nHvala na dokumentima. Vidimo se sutra oko deset, pa idemo zajedno do banke.\n\nPozdrav,\nMarko",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Jesi za kavu poslije posla? Mogu doći oko pet, javi mi ako ti ne odgovara vrijeme.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Poštovani,\n\nZahvaljujemo na prijavi. Vaš zahtjev je zaprimljen i odgovor ćemo poslati u roku od tjedan dana.\n\nS poštovanjem,\nOdjel za korisnike",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Bilješke sa sastanka, 2. prosinca:\n- Provjeriti proračun za sljedeći kvartal\n- Dogovoriti termin s knjigovođom\n- Naručiti novi papir za pisač\n- Rezervirati dvoranu za petak",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Ivan Horvat\nIlica 25\n10000 Zagreb\nHrvatska",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Bakin recept za palačinke:\n1. Umutiti jaja, mlijeko i brašno u glatku smjesu.\n2. Dodati malo soli i žličicu ulja.\n3. Peći na vrućoj tavi po minutu sa svake strane.\n4. Posložiti s marmeladom ili čokoladom po želji.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Popis za kupnju: kruh, mlijeko, jaja, maslac, kava, rajčice, bosiljak, ulje, sapun za suđe",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Djeca imaju trening u pet, pokupi ih ispred škole i javi mi kad budete kod kuće.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Susjedi prodaju stari ormar i nekoliko stolica, pitaj ih za cijenu ako te zanima.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Vodoinstalater je popravio slavinu, ali će doći opet u srijedu provjeriti tlak u cijevima.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Sretan rođendan, nadam se da ćeš se lijepo provesti, donijet ćemo tortu oko šest.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Vlak kasni dvadesetak minuta, stići ću u ured oko pola deset.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Možeš li mi poslati prošlogodišnje račune? Treba ih računovođa do kraja mjeseca.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Napokon smo odabrali boju za dnevnu sobu, nježno sivu koja će pristajati starim policama.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Djeca imaju pregled kod zubara u četiri, pokupi ih malo ranije iz škole u utorak.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Ostavila sam kišobran kod tebe sinoć, nema žurbe, donesi ga kad budeš u prolazu.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Podsjetnik: obnovi putovnicu prije putovanja u ožujku, stara ističe u travnju.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Susjedi imaju prodaju stvari ovaj vikend, spominjali su stari namještaj i bicikl.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Trebali bismo posaditi vrt ove proljeti, možda rajčice i bosiljak kao prošle godine.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Paket je konačno stigao, ali jedna šalica je pukla u transportu, prijavljujem dostavi.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Možeš li uzeti drva na povratku? Navečer je sve hladnije i ostalo nam je jako malo.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Upisala sam se na tečaj keramike utorkom, lijepo je opustiti se nakon posla.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Podijelimo račun s ručka, ispada oko dvadeset kuna po osobi s napojnicom.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Stanodavac je konačno pristao popraviti grijanje, majstor bi trebao doći ovaj tjedan.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Možeš li vratiti ljestve susjedima? Posudili smo ih prije mjesec dana i potpuno zaboravili.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Zbor ima božićnu misu dvadesetog ove godine, počinje u sedam navečer.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Dvorana u hotelu je već rezervirana za vjenčanje, treba nam rezervna lokacija.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Uči za ispit cijeli vikend, pa budimo tiši kod kuće u subotu.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Trebamo odabrati novog dobavljača kave za ured, trenutni stalno nema zrna.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Let je premješten na četvrtak ujutro, pa ću vratiti auto dan kasnije nego što smo planirali.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Molim te javi mi kad stigneš, roditelji pitaju u koliko sati dolazimo na večeru.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Komšinica je ostavila paket ispred vrata, pokupi ga kad dođeš s posla.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Sutra idemo na tržnicu po povrće, treba nam krumpir, luk i malo peršina.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Teta je nazvala, pita hoćemo li doći na ručak u nedjelju oko jedan.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Auto je na servisu do petka, mehaničar kaže da je kočnica gotova do podneva.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Treba platiti račun za struju i vodu do petnaestog, inače stiže opomena.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Baka pita možemo li joj donijeti lijekove iz apoteke na putu kući.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Sastanak roditelja je pomaknut na osam navečer umjesto na šest.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Prijatelji dolaze u posjet subotom, trebamo pripremiti sobu za gosta.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "Pošta je zatvorena poslije dva, pa idi ranije ako šalješ paket.",
            expect: None,
            category: "ordinary-hr",
        },
        Sample {
            text: "| Name | Age | City |\n|------|-----|------|\n| Ana | 30 | Zagreb |\n| Marko | 25 | Split |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Product | Price | Qty |\n|:--------|------:|:---:|\n| Widget | 9.99 | 3 |\n| Gadget | 14.50 | 1 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Task | Owner | Status |\n| --- | --- | --- |\n| Design | Ana | Done |\n| Build | Marko | In progress |\n| Test | Iva | Pending |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| a | b |\n|---|:-:|\n| 1 | 2 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Day | Temp (C) |\n|-----|---------:|\n| Mon | 12 |\n| Tue | 15 |\n| Wed | 11 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "Here's the comparison:\n\n| Plan | Price | Storage |\n|------|-------|---------|\n| Basic | $5 | 10GB |\n| Pro | $12 | 100GB |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| ID | Email | Role |\n|----|-------|------|\n| 1 | ana@example.com | admin |\n| 2 | marko@example.com | editor |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Country | Capital |\n|---------|---------|\n| Croatia | Zagreb |\n| France | Paris |\n| Japan | Tokyo |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Metric | Q1 | Q2 |\n|--------|----|----|\n| Revenue | 120k | 135k |\n| Costs | 80k | 85k |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Item | Checked |\n|------|:-------:|\n| Passport | yes |\n| Tickets | yes |\n| Hotel | no |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| # | Name | Score |\n|---|------|------:|\n| 1 | Team A | 42 |\n| 2 | Team B | 38 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Field | Type | Required |\n|-------|------|----------|\n| name | string | yes |\n| age | number | no |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Month | Income | Expenses |\n|-------|-------:|---------:|\n| Jan | 3000 | 2200 |\n| Feb | 3100 | 2400 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Server | Region | Status |\n|--------|--------|--------|\n| web-1 | eu-west | up |\n| web-2 | eu-west | down |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "| Course | Credits |\n|--------|---------|\n| Math 101 | 4 |\n| History 201 | 3 |\n| Physics 150 | 5 |",
            expect: Some(Format::Table),
            category: "markdown-table",
        },
        Sample {
            text: "name,age,city\n\"Doe, J\",30,Zagreb\nAna,31,Split",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "id,product,price\n1,Widget,9.99\n2,Gadget,14.50\n3,\"Thing, Deluxe\",22.00",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "date,amount,note\n2024-01-05,120.50,\"Rent, January\"\n2024-01-10,45.00,Groceries",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "first_name,last_name,email\nAna,Kovac,ana.kovac@example.com\nMarko,Peric,marko.peric@example.com",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "sku,qty,warehouse\nA100,5,\"North, Bay 2\"\nA101,12,South",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "team,wins,losses\nFalcons,10,4\nHawks,8,6\nEagles,\"7, forfeit\",7",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "title,author,year\n\"War and Peace\",Tolstoy,1869\n\"1984\",Orwell,1949",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "city,population,country\nZagreb,790000,Croatia\nSplit,\"178,000\",Croatia",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "student,grade,subject\nIva,A,Math\nLuka,B,\"Physics, Lab\"\nMia,A,Chemistry",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "invoice,client,total\nINV-001,\"Acme, Inc.\",1500.00\nINV-002,Globex,2300.00",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "timestamp,event,user\n09:00,login,ana\n09:05,\"logout, timeout\",marko",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "code,description,stock\nX1,\"Red, Large\",0\nX2,\"Blue, Small\",14",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "name,role,dept\nAna,Manager,\"Sales, EU\"\nTom,Engineer,R&D",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "ticket,priority,assignee\nT-12,High,\"Lee, K\"\nT-13,Low,Novak",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "name,phone,note\nAna,555-0101,\"call after 5, please\"\nMarko,555-0102,n/a",
            expect: Some(Format::Table),
            category: "csv",
        },
        Sample {
            text: "Here's a quick sketch of the flow we discussed:\n\n```mermaid\nflowchart LR\nUser-->API\nAPI-->DB\n```\n\nLet me know if that matches what you had in mind.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Thanks for the call. I sketched the sequence below so we're aligned:\n\n```mermaid\nsequenceDiagram\nClient->>Server: request\nServer->>DB: query\nDB-->>Server: rows\nServer-->>Client: response\n```\n\nShout if anything looks off.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Attaching the state machine for the order lifecycle as we talked about this morning.\n\n```mermaid\nstateDiagram-v2\n[*] --> Pending\nPending --> Paid\nPaid --> Shipped\nShipped --> [*]\n```\n\nHappy to adjust the transitions.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Quick ER sketch for the new schema, nothing final yet:\n\n```mermaid\nerDiagram\nUSER ||--o{ ORDER : places\nORDER ||--|{ ITEM : contains\n```\n\nWe can refine the cardinalities later.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "I put together a rough class diagram for the module:\n\n```mermaid\nclassDiagram\nclass Account\nclass User\nUser --> Account\n```\n\nFeedback welcome before I start coding.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "For the retro, here's how the deploy pipeline looks today:\n\n```mermaid\nflowchart TD\nBuild-->Test\nTest-->Deploy\nDeploy-->Monitor\n```\n\nWe should talk about adding a rollback step.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Draft of the auth flow for the review tomorrow:\n\n```mermaid\nsequenceDiagram\nUser->>App: login\nApp->>Auth: verify\nAuth-->>App: token\n```\n\nI'll walk through it live too.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Sharing the onboarding steps as a diagram since the doc got long:\n\n```mermaid\nflowchart LR\nSignup-->Verify-->Welcome\n```\n\nTell me if a step is missing.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Here's where we landed on the support ticket states:\n\n```mermaid\nstateDiagram-v2\nOpen --> InProgress\nInProgress --> Resolved\nResolved --> Closed\n```\n\nOpen to renaming any of these.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "A rough picture of how the services talk to each other, based on today's whiteboard:\n\n```mermaid\nflowchart LR\nWeb-->Gateway\nGateway-->Orders\nGateway-->Users\n```\n\nMore detail to follow once we confirm with the backend team.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Putting this here before I forget: the checkout sequence we sketched.\n\n```mermaid\nsequenceDiagram\nCart->>Payment: charge\nPayment-->>Cart: receipt\n```\n\nWill expand with error paths next.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "For context, here's the entity relationship from the whiteboard session:\n\n```mermaid\nerDiagram\nCUSTOMER ||--o{ INVOICE : has\n```\n\nLet's confirm the naming in tomorrow's sync.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Just a reminder of the class hierarchy we agreed on last week:\n\n```mermaid\nclassDiagram\nAnimal <|-- Dog\nAnimal <|-- Cat\n```\n\nI'll add methods once the interfaces are settled.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Quick note before the meeting, here's the current build flow:\n\n```mermaid\nflowchart TD\nCommit-->CI\nCI-->Artifact\nArtifact-->Release\n```\n\nWe can discuss changes live.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "Sending the data flow sketch we did on the call, in case it's useful for the writeup:\n\n```mermaid\nflowchart LR\nSensor-->Ingest-->Store-->Dashboard\n```\n\nLet me know if labels should change.",
            expect: Some(Format::Mermaid),
            category: "mermaid-in-prose",
        },
        Sample {
            text: "resource \"aws_s3_bucket\" \"b\" {\n  bucket = \"x\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"aws_instance\" \"web\" {\n  ami           = \"ami-0abc123\"\n  instance_type = \"t3.micro\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "variable \"region\" {\n  default = \"us-east-1\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "provider \"aws\" {\n  region = \"eu-west-1\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "module \"vpc\" {\n  source = \"./modules/vpc\"\n  cidr   = \"10.0.0.0/16\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "output \"bucket_name\" {\n  value = aws_s3_bucket.b.bucket\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"google_storage_bucket\" \"static\" {\n  name     = \"my-static-site\"\n  location = \"EU\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"azurerm_resource_group\" \"rg\" {\n  name     = \"my-rg\"\n  location = \"westeurope\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "variable \"instance_count\" {\n  type    = number\n  default = 2\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"aws_security_group\" \"web\" {\n  name = \"web-sg\"\n  ingress {\n    from_port = 443\n    to_port   = 443\n  }\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "provider \"google\" {\n  project = \"my-project\"\n  region  = \"us-central1\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"kubernetes_deployment\" \"app\" {\n  metadata {\n    name = \"app\"\n  }\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "module \"network\" {\n  source = \"terraform-aws-modules/vpc/aws\"\n  name   = \"main-vpc\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "resource \"aws_lambda_function\" \"fn\" {\n  function_name = \"process\"\n  handler       = \"index.handler\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "variable \"environment\" {\n  description = \"deployment environment\"\n  default     = \"staging\"\n}",
            expect: Some(Format::Code),
            category: "hcl",
        },
        Sample {
            text: "The web app calls the Orders API, which writes to Postgres and publishes events to Kafka. A worker consumes the queue and sends emails.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "Users hit the frontend, which talks to the gateway. The gateway routes requests to the Users service and the Billing service, and both store data in their own database.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The mobile client sends requests to the API gateway, which forwards them to the microservices. Each microservice reads from its own cache and writes to a shared database.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The ingestion pipeline reads events from a Kafka topic, processes them in a worker, and stores the results in a data warehouse for the dashboard to query.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "Our checkout service calls the payment gateway over HTTPS, then publishes an order-completed event that the shipping worker consumes from the queue.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The scheduler triggers a cron job every night that queries the database, generates a report, and uploads it to a storage bucket for the analytics team.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "Requests from the client go through a load balancer to one of several backend servers, each of which connects to a shared Redis cache and a Postgres cluster.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The notification service subscribes to events on the bus, then sends push notifications through a third-party provider and logs the result back to the database.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The search service indexes documents from the main database and serves queries to the frontend through a dedicated endpoint behind the API gateway.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The authentication service issues tokens that the other services validate; the gateway proxies every request and forwards the token to the downstream service.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The data pipeline fetches records from the external API, stores raw payloads in a bucket, and triggers a worker that transforms and loads them into the warehouse.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The chat server hosts websocket connections from clients, publishes messages onto a message bus, and the history worker consumes them and writes them to storage.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The billing worker polls the queue for new invoices, calls the payment service for each one, and updates the database once the charge succeeds.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The recommendation service queries the cache first and falls back to the database, then streams results back to the client through the gateway.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
        Sample {
            text: "The deployment pipeline builds the container, pushes it to the registry, and triggers the orchestrator which deploys it to the cluster and notifies the on-call channel.",
            expect: Some(Format::Prose),
            category: "architecture-prose",
        },
    ]
}

#[test]
fn corpus_detection_quality() {
    let all = samples();
    assert!(all.len() >= 150, "corpus has only {} samples", all.len());
    let ordinary: Vec<_> = all.iter().filter(|s| s.expect.is_none()).collect();
    let structured: Vec<_> = all.iter().filter(|s| s.expect.is_some()).collect();
    assert!(
        ordinary.len() * 2 >= all.len(),
        "need at least half ordinary samples, got {} of {}",
        ordinary.len(),
        all.len()
    );

    let mut ordinary_failures = Vec::new();
    for s in &ordinary {
        let got = detect(s.text, Some(s.text))[0].format;
        if !matches!(got, Format::Text | Format::Prose | Format::Url) {
            ordinary_failures.push((s.category, s.text, got));
        }
    }
    for (cat, text, got) in &ordinary_failures {
        eprintln!("ORDINARY MISDETECTED [{cat}] as {got:?}: {text:?}");
    }

    use std::collections::BTreeMap;
    let mut per_category: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut total_correct = 0;
    for s in &structured {
        let expect = s.expect.unwrap();
        let got = detect(s.text, Some(s.text))[0].format;
        let entry = per_category.entry(s.category).or_default();
        entry.1 += 1;
        if got == expect {
            entry.0 += 1;
            total_correct += 1;
        } else {
            eprintln!(
                "STRUCTURED MISS [{}] wanted {:?} got {:?}: {:?}",
                s.category, expect, got, s.text
            );
        }
    }

    eprintln!(
        "corpus size: {} ({} ordinary, {} structured)",
        all.len(),
        ordinary.len(),
        structured.len()
    );
    eprintln!(
        "ordinary false positives: {}/{}",
        ordinary_failures.len(),
        ordinary.len()
    );
    for (cat, (correct, total)) in &per_category {
        eprintln!(
            "  {cat}: {correct}/{total} = {:.1}%",
            100.0 * *correct as f64 / *total as f64
        );
    }
    let recall = total_correct as f64 / structured.len() as f64;
    eprintln!("overall structured recall: {:.1}%", recall * 100.0);

    assert!(
        ordinary_failures.is_empty(),
        "{} ordinary samples were misdetected as something other than Text/Prose/Url",
        ordinary_failures.len()
    );
    assert!(
        recall >= 0.95,
        "structured recall {:.1}% is below the 95% bar",
        recall * 100.0
    );
}

#[cfg(test)]
mod review2_additions {
    use super::*;

    pub fn samples() -> Vec<Sample> {
        vec![
            Sample {
                text: "From: Marko\nTo: Ana\nSubject: Re: invoice\nDate: 3 Dec 2026\n\nHi, the total is 1,200.50, not 1,250.",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "From: Ana\nTo: Marko\nSubject: Lunch\nDate: 4 Dec 2026\n\nAre we still on for lunch at noon?",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "From: HR\nSubject: Holiday schedule\n\nPlease submit your requests by Friday.",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "To: Everyone\nSubject: Office closed\n\nThe office will be closed on Monday for maintenance.",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "FROM: The whole team\n\nGreat job on the launch this week!",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "name: not sure yet\ndate: tomorrow\nplace: somewhere nice",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Cijena: 25,00 EUR\nKoličina: 3\nUkupno: 75,00 EUR",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Meeting notes\nAttendees: Ana, Marko, Petra\nDecisions: move launch to January, keep scope\nActions: Ana -> contract, Marko -> budget",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "mood: pretty good actually\nweather: a bit cold\nplan: stay in tonight",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "ime: još nije sigurno\ndatum: sutra\nmjesto: negdje lijepo",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "let me know if you want to select a date; from my side any day works. where should we meet?",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "let's grab dinner later; I should be free after six, just tell me where.",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "javi mi ako želiš odabrati datum; s moje strane svaki dan odgovara, gdje da se nađemo?",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "let the kids pick the movie; they always argue about it anyway.",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Breakfast, 8:00\nLunch, 12:30\nDinner, 19:00",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Dinner, 7pm\nMovie, 9pm",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Milk, 2L\nBread, 1 loaf\nEggs, 12",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Petra, 555-0199\nIvan, 555-0147",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "Vlaška 12, Zagreb\nIlica 5, Zagreb",
                expect: None,
                category: "ordinary-review2",
            },
            Sample {
                text: "FROM rust:1.98\nWORKDIR /app\nCOPY . .\nRUN cargo build --release\nCMD [\"./app\"]",
                expect: Some(Format::Code),
                category: "dockerfile",
            },
            Sample {
                text: "FROM python:3.12-slim\nWORKDIR /srv\nCOPY requirements.txt .\nRUN pip install -r requirements.txt\nCOPY . .\nCMD [\"python\", \"app.py\"]",
                expect: Some(Format::Code),
                category: "dockerfile",
            },
            Sample {
                text: "FROM node:20 AS build\nWORKDIR /app\nCOPY package.json .\nRUN npm install\nCOPY . .\nRUN npm run build\nFROM nginx:alpine\nCOPY --from=build /app/dist /usr/share/nginx/html",
                expect: Some(Format::Code),
                category: "dockerfile",
            },
            Sample {
                text: "FROM golang:1.22\nENV CGO_ENABLED=0\nWORKDIR /src\nCOPY . .\nRUN go build -o /app\nENTRYPOINT [\"/app\"]",
                expect: Some(Format::Code),
                category: "dockerfile",
            },
            Sample {
                text: "Traceback (most recent call last):\n  File \"app.py\", line 10, in <module>\n    main()\nValueError: bad input",
                expect: Some(Format::Code),
                category: "traceback",
            },
            Sample {
                text: "Traceback (most recent call last):\n  File \"server.py\", line 42, in handle\n    return process(data)\n  File \"server.py\", line 12, in process\n    return data[\"id\"]\nKeyError: 'id'",
                expect: Some(Format::Code),
                category: "traceback",
            },
            Sample {
                text: "Exception in thread \"main\" java.lang.NullPointerException\n	at com.example.App.run(App.java:21)\n	at com.example.App.main(App.java:9)",
                expect: Some(Format::Code),
                category: "traceback",
            },
            Sample {
                text: "TypeError: Cannot read properties of undefined (reading 'name')\n    at Object.<anonymous> (/app/index.js:14:18)\n    at Module._compile (node:internal/modules/cjs/loader:1105:14)",
                expect: Some(Format::Code),
                category: "traceback",
            },
            Sample {
                text: "id;name;amount\n1;Ana;12,5\n2;Marko;7,0",
                expect: Some(Format::Table),
                category: "csv-semicolon",
            },
            Sample {
                text: "sku;qty;price\nA100;5;9,99\nA101;2;14,50",
                expect: Some(Format::Table),
                category: "csv-semicolon",
            },
            Sample {
                text: "date;event;user\n2026-01-05;login;ana\n2026-01-05;logout;marko",
                expect: Some(Format::Table),
                category: "csv-semicolon",
            },
            Sample {
                text: "ime;prezime;grad\nAna;Kovač;Zagreb\nMarko;Perić;Split",
                expect: Some(Format::Table),
                category: "csv-semicolon",
            },
            Sample {
                text: "id|name|price\n1|Widget|9.99\n2|Gadget|14.50",
                expect: Some(Format::Table),
                category: "csv-pipe",
            },
            Sample {
                text: "sku|qty|warehouse\nA100|5|North\nA101|12|South",
                expect: Some(Format::Table),
                category: "csv-pipe",
            },
            Sample {
                text: "date|amount|note\n2026-01-05|120.50|Rent\n2026-01-10|45.00|Groceries",
                expect: Some(Format::Table),
                category: "csv-pipe",
            },
            Sample {
                text: "Here's a quick sketch of the flow we discussed:\n\n~~~mermaid\nflowchart LR\nUser-->API\nAPI-->DB\n~~~\n\nLet me know if that matches what you had in mind.",
                expect: Some(Format::Mermaid),
                category: "mermaid-tilde-fence",
            },
            Sample {
                text: "Attaching the state machine as we talked about this morning.\n\n~~~mermaid\nstateDiagram-v2\n[*] --> Pending\nPending --> Paid\nPaid --> Shipped\nShipped --> [*]\n~~~\n\nHappy to adjust the transitions.",
                expect: Some(Format::Mermaid),
                category: "mermaid-tilde-fence",
            },
            Sample {
                text: "~~~mermaid\nflowchart LR\nA-->B\n~~~",
                expect: Some(Format::Mermaid),
                category: "mermaid-tilde-fence",
            },
            Sample {
                text: "Quick class sketch, nothing final yet:\n\n~~~mermaid\nclassDiagram\nclass Account\nclass User\nUser --> Account\n~~~\n\nFeedback welcome.",
                expect: Some(Format::Mermaid),
                category: "mermaid-tilde-fence",
            },
            Sample {
                text: "name,score\nAna,95\nMarko,88",
                expect: Some(Format::Table),
                category: "csv-2col-header",
            },
            Sample {
                text: "year,count\n2024,10\n2025,25",
                expect: Some(Format::Table),
                category: "csv-2col-header",
            },
        ]
    }

    #[test]
    fn detection_quality() {
        let all = samples();
        let ordinary: Vec<_> = all.iter().filter(|s| s.expect.is_none()).collect();
        let structured: Vec<_> = all.iter().filter(|s| s.expect.is_some()).collect();
        let mut ordinary_failures = Vec::new();
        for s in &ordinary {
            let got = detect(s.text, Some(s.text))[0].format;
            if !matches!(got, Format::Text | Format::Prose | Format::Url) {
                ordinary_failures.push((s.category, s.text, got));
            }
        }
        for (cat, text, got) in &ordinary_failures {
            eprintln!("ORDINARY MISDETECTED [{cat}] as {got:?}: {text:?}");
        }
        let mut structured_failures = Vec::new();
        for s in &structured {
            let expect = s.expect.unwrap();
            let got = detect(s.text, Some(s.text))[0].format;
            if got != expect {
                structured_failures.push((s.category, s.text, expect, got));
            }
        }
        for (cat, text, expect, got) in &structured_failures {
            eprintln!("STRUCTURED MISS [{cat}] wanted {expect:?} got {got:?}: {text:?}");
        }
        eprintln!(
            "review2 additions: {} ordinary ({} wrong), {} structured ({} wrong)",
            ordinary.len(),
            ordinary_failures.len(),
            structured.len(),
            structured_failures.len()
        );
        assert!(
            ordinary_failures.is_empty(),
            "{} ordinary samples misdetected",
            ordinary_failures.len()
        );
        assert!(
            structured_failures.is_empty(),
            "{} structured samples missed",
            structured_failures.len()
        );
    }
}
