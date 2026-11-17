# Cerebras: proof for the credit row (checked 2026-11-17)

Read with WebFetch on 2026-11-17, which returns a summary of each page. Open each page to confirm the exact wording.

## Sign-up
- https://inference-docs.cerebras.ai/quickstart: "Visit the Cloud Console and sign up or log in." The link is https://cloud.cerebras.ai (with a campaign tracking query, left out in the row).
- Key: "Navigate to API Keys in the left nav bar to create a key." Key page in the docs: https://inference-docs.cerebras.ai/console/api-keys.md. The row links the console itself, https://cloud.cerebras.ai, where that nav bar is.
- Card: https://inference-docs.cerebras.ai/quickstart does not mention a credit card or payment method.

## Base URL
- https://inference-docs.cerebras.ai/resources/openai: "https://api.cerebras.ai/v1".

## The credit (kind: credit, needs_card: true)
- https://www.cerebras.ai/pricing: "Add a valid payment method to receive a one-time $5 promotional credit."
- "The credit expires 30 days after activation."
- "You will not be charged or automatically enrolled in paid usage."
- "API and Playground access will pause when the credit expires or is exhausted unless you separately purchase PayGo credits."
- https://inference-docs.cerebras.ai/support/rate-limits: "These limits apply while you use the $5 in Free Trial credits."
- The pricing page calls it a promotional credit, not a free tier. The row is kept because the page names a free amount, and the card line is written as needs_card true.

## Models and limits
From the Free Trial table at https://inference-docs.cerebras.ai/support/rate-limits (columns RPM, Uncached TPM, Total TPM, TPH, TPD):
- `gpt-oss-120b`: RPM 5, Uncached TPM 30K, Total TPM 90K, TPH 1M, TPD 1M. The row takes requests_per_minute 5, tokens_per_minute 30000 (the uncached figure: a first request has no cache), tokens_per_day 1000000.
- `qwen-3.8-27b`: RPM 300, Uncached TPM 150K, Total TPM 750K (footnote 2 on the page), TPH N/A, TPD N/A. The row takes requests_per_minute 300, tokens_per_minute 150000 (uncached), tokens_per_day null.
- The table has no requests-per-day or context column, so both are null. The page does not state the context length of these models: context_tokens is null.
- The page's model list is linked from the pricing page and was not read in full: the two ids come from the Free Trial table only.

## Data terms: Unknown
- https://www.cerebras.ai/other-terms-and-policies: the page holds navigation and links to the EULA and Terms of Sale. It states no training rule. The EULA was not read, so the value is Unknown.
