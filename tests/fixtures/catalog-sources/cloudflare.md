# Cloudflare Workers AI: proof for the renewing row (checked 2026-11-17)

Read with WebFetch on 2026-11-17, which returns a summary of each page. Open each page to confirm the exact wording.

## Free allowance
- https://developers.cloudflare.com/workers-ai/platform/pricing/: "Our free allocation allows anyone to use a total of 10,000 Neurons per day at no charge."
- "All limits reset daily at 00:00 UTC."
- "To use more than 10,000 Neurons per day, you need to sign up for the Workers Paid plan."
- The page says some models need a paid billing method (Workers Paid plan or prepaid AI Gateway credits). The row names the one model below, and that model's billing is not checked: open the page before publishing.
- Card: the page does not mention a credit card for free use: needs_card is null.
- The allowance is in Neurons, not requests or tokens, so every per-request and per-token limit is null.

## Sign-up and key
- https://developers.cloudflare.com/workers-ai/get-started/rest-api/: "In the Cloudflare dashboard, go to the Workers AI page." (link https://dash.cloudflare.com/?to=/:account/ai/workers-ai)
- "Select Create a Workers AI API Token."
- "For Get Account ID, copy the value for Account ID."
- "Sign up for a Cloudflare account if you have not already."
- The sign-up page https://dash.cloudflare.com/sign-up returned HTTP 403 to WebFetch, so the sign-up link is the dashboard link above. Open it to confirm.

## Base URL
- https://developers.cloudflare.com/workers-ai/configuration/open-ai-compatibility/: "https://api.cloudflare.com/client/v4/accounts/${env.CLOUDFLARE_ACCOUNT_ID}/ai/v1". The row writes ACCOUNT_ID in place of the variable. The account id is the user's own; the app must replace it.

## Model
- Example id on the same page: "@cf/meta/llama-3.1-8b-instruct". Context length: not stated on any page read today, so context_tokens is null. The model catalog page https://developers.cloudflare.com/workers-ai/models/ lists bare names (such as `llama-3.1-8b-instruct` style entries) and did not confirm the @cf ids, so the id is taken from the compatibility page example only.
- Jobs and good_for are the row author's plain reading of a small instruct model, not a page statement.

## Data terms: No training
- https://developers.cloudflare.com/workers-ai/platform/data-usage/: "Cloudflare does not use Customer Content processed by Workers AI to train AI models."
- The same page, in the safety and legal exceptions: "such Customer Content is not used to train AI models or improve Cloudflare or third-party products or services."

The base address holds the literal word ACCOUNT_ID: the person's own account id goes there. A page that uses this row must ask for it and never call the address as written.
