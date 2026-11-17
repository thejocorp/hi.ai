# Google AI Studio (Gemini API): proof for the free rows (checked 2026-11-17)

Pages read raw with curl on 2026-11-17, tags stripped. Each line gives the fact, the page and the sentence or row copied from that text.

## Sign-up and key
- Key page https://ai.google.dev/gemini-api/docs/api-key: "{% button href="https://aistudio.google.com/apikey" variant="ais" %}Create or view a Gemini API Key{% /button %}" and "You can manage your projects and keys directly in [Google AI Studio](https://aistudio.google.com/apikey)."
- Sign-up URL https://aistudio.google.com is the Google AI Studio home (the key page links to it).
- Free tier note on the same page: "Imported projects may need [project verification](/docs/verification) before they can use the Gemini API free tier."

## Base URL
- https://ai.google.dev/gemini-api/docs/openai: `base_url="https://generativelanguage.googleapis.com/v1beta/openai/"` (Python) and `baseURL: "https://generativelanguage.googleapis.com/v1beta/openai/"` (TypeScript).

## Models and free price
- https://ai.google.dev/gemini-api/docs/models/gemini-3.5-flash-lite: model code `gemini-3.5-flash-lite`; "Input token limit** 1,048,576".
- https://ai.google.dev/gemini-api/docs/models/gemini-3.8-flash: model code `gemini-3.8-flash`; "Input token limit** 1,048,576".
- https://ai.google.dev/gemini-api/docs/pricing: section "Gemini 3.5 Flash-Lite" lists "Input price" followed by "Free of charge"; section "Gemini 3.8 Flash" lists "Input price" followed by "Free of charge".

## Limits
- https://ai.google.dev/gemini-api/docs/rate-limits says rate limits "vary depending on the specific model being used". The page gives no free requests-per-minute or requests-per-day figure for these two models, so both limit fields are null. The 1,500 RPD on that page is for Grounding with Google Search, not for these models, and is not used.

## Data terms: may train
- https://ai.google.dev/gemini-api/terms (section Unpaid Services): "When you use Unpaid Services, including, for example, Google AI Studio and the unpaid quota on Gemini API, Google uses the content you submit to the Services and any generated responses to provide, improve, and develop Google products and services and machine learning technologies, including Google's enterprise features, products, and services, consistent with our Privacy Policy."
- Second read on 2026-11-17: the sentence is on the terms page word for word. Content that is used to "improve, and develop ... machine learning technologies" is what the catalog means by may train, so the row warns about it. Human review is also stated: "human reviewers may read, annotate, and process your API input and output."
