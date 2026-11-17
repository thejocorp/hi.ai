# OpenRouter: proof for the free row (checked 2026-11-17)

Each line: the fact, the page, and the sentence copied from the page. The pages were read raw with curl on 2026-11-17 and tags stripped; the sentences below are copied from that text.

## Sign-up and key
- Sign-up: https://openrouter.ai. The fetched page says: "Sign up / log in URL: https://openrouter.ai" (the page asks the reader to sign up at that address). Checked 2026-11-17.
- Key page: https://openrouter.ai/docs/api-reference/authentication (page says) "Create one on the [API keys page](https://openrouter.ai/keys)" and "To use an API key, [first create your key](https://openrouter.ai/keys)." Checked 2026-11-17.
- Key form: "Give it a name and choose a credit limit (or no limit)."
- Account: the page does not say an account is required in a sentence; it mentions keys "created for you during onboarding". Not stated in a sentence, so needs_card is null and ease is set from the sign-up flow.

## Base URL
- https://openrouter.ai/docs/quickstart: "TypeScript: `baseURL: 'https://openrouter.ai/api/v1',`" and "Python: `base_url="https://openrouter.ai/api/v1",`".

## Free model
- Model id and context: the public list https://openrouter.ai/api/v1/models (read raw on 2026-11-17, 470 models, 14 ids ending in `:free`, each with prompt and completion price "0"). Context from its `context_length` field: `inclusionai/ling-3.2-flash:free` 1048576; `cohere/north-mini-code:free` 256000; `google/gemma-4-31b-it:free` 262144; `nvidia/nemotron-3-ultra-550b-a55b:free` 1000000.
- Free variant rule: https://openrouter.ai (homepage) says "Free tier: models with the `:free` variant cost nothing, and the free models router at `openrouter/free` picks one for you." It also says free usage is rate limited per day, and buying credits raises that limit.

## Limits (per model, same for free models)
- https://openrouter.ai/docs/api-reference/limits: "If you're using a free model variant (with an ID ending in `:free`), the following limits apply:". The table gives 20 requests per minute for both tiers.
- Daily: "purchase at least 10 credits to raise your daily limit". Accounts under 10 credits: 50 requests per day. Accounts with at least 10 credits: 1,000 requests per day. The row carries 50 (the lower value); the 1,000 is not in the row.
- https://openrouter.ai/docs/faq: "If you have purchased at least 10 credits, the free models will be limited to 1000 requests per day." and "These models have low rate limits (50 requests per day total) and are usually not suitable for production use."
- Tokens per minute and per day: not stated, left out.

## Data terms: Unknown
Free models are served by upstream providers, and the page does not name the upstream provider for each free model. The OpenRouter pages say:
- https://openrouter.ai/docs/faq: "We work with all providers to, when possible, ensure that prompts and completions are not logged or used for training."
- https://openrouter.ai/docs/faq: "Providers that do log, or where we have been unable to confirm their policy, will not be routed to unless the model training toggle is switched on in the privacy settings tab."
- https://openrouter.ai/docs/faq: "Prompt and completion are not logged by default."
- Not re-read today: https://openrouter.ai/privacy (the upstream-training sentence in the research lead). It is not used as a fact in this row.
The per-model policy is not stated on an official page, so the value is Unknown.

Second read, same day, of the public model list https://openrouter.ai/api/v1/models: `inclusionai/ling-3.2-flash:free` has `context_length` 1048576 and prompt and completion price 0. The row takes 1048576. The limits page source holds FREE_MODEL_RATE_LIMIT_RPM=20, FREE_MODEL_NO_CREDITS_RPD=50 and FREE_MODEL_CREDITS_THRESHOLD=10.

## Added models (job 2, 2026-11-17)
- The limits page above applies to every `:free` model: 20 requests per minute and 50 requests per day for accounts under 10 credits. The three added models take these limits.
- Jobs were chosen for different work: `cohere/north-mini-code:free` (coding help, judge), `google/gemma-4-31b-it:free` (general chat, idea and enhance), `nvidia/nemotron-3-ultra-550b-a55b:free` (hard reasoning, judge and brain).
- Per-model data policy is not on the page, so the row keeps data terms Unknown.
