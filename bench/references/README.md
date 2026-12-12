# Example reference renders

One compact PNG per shipped skill example (`skills/crtalo/examples/*.json`),
rendered on a real isolated headless service by the bench harness.
`bench/run.py examples` compares each fresh render against these files
(tolerance and max differing share per example in
`bench/expectations.json`); `bench/run.py validate` fails when any is
missing, is not a PNG, or exceeds 600000 bytes.

Regenerate after an intended render change (review the picture first):

```sh
python3 bench/run.py examples --update-references            # all 18
python3 bench/run.py examples --only sales-chart --update-references
```

Fixture references (ordinary/script bench fixtures) live separately in
`bench/fixtures/references/` and regenerate with
`python3 bench/run.py fixtures --update-references`.

| Reference | Example |
|---|---|
| `annotate-screenshot.png` | `annotate-screenshot` |
| `checkout-plan.png` | `checkout-plan` |
| `cloud-architecture.png` | `cloud-architecture` |
| `dashboard-linked-charts.png` | `dashboard-linked-charts` |
| `feature-tour-scenes.png` | `feature-tour-scenes` |
| `fox-sleeping.png` | `fox-sleeping` |
| `import-diagrams.png` | `import-diagrams` |
| `large-document-bulk-edit.png` | `large-document-bulk-edit` |
| `login-sequence.png` | `login-sequence` |
| `login-wireframe.png` | `login-wireframe` |
| `orders-erd.png` | `orders-erd` |
| `presentation-five-slides.png` | `presentation-five-slides` |
| `sales-chart.png` | `sales-chart` |
| `screenshot-pins-callouts.png` | `screenshot-pins-callouts` |
| `script-restyle-existing.png` | `script-restyle-existing` |
| `script-rollback-recovery.png` | `script-rollback-recovery` |
| `teapot-still-life.png` | `teapot-still-life` |
| `timeline-milestones.png` | `timeline-milestones` |
