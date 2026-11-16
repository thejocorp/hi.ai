// The guide: it helps a person understand what graph prompting is, what context watching is, skills, RAG, the brain.
// A helper that explains how things work, what they do and why, with a toggle to turn it on and off.
// One card under each page's title: what the page is, why it matters, how it works, one thing to try, and the
// terms it uses. The switch in the title bar turns it on and off for every page; the choice stays in this browser.
(() => {
  const TERMS = {
    'agent': ['Agent', 'A program that takes a task and works on it in a loop: a language model decides the next step, then uses tools such as reading files, running commands or searching the web, until the task is done. hi.ai drives the CLI agents installed on this computer.'],
    'model': ['Model', 'The language model an agent runs on. Larger models reason better and cost more; small ones are fast and cheap. In hi.ai each job can use its own model, so you pay for strength only where it counts.'],
    'token': ['Token', 'The unit a model reads and writes, about four characters of English text. Price, speed and the size limit of the context are all counted in tokens.'],
    'context': ['Context', 'Everything the model sees when it writes one answer: its instructions, rules, files, tool descriptions and the conversation so far. It has a fixed size limit, and every token in it is paid for again on every turn.'],
    'start-load': ['Start load', 'The part of the context an agent loads before you type a word: system prompt, rules files, skill descriptions, tool definitions and memory. Watching it shows where tokens go and what to cut, which makes every session cheaper and keeps the model focused.'],
    'skill': ['Skill', 'A folder with a SKILL.md file that teaches an agent one kind of job. At the start the agent sees only each skill\'s one line description; it reads the full file when a task matches. Many skills therefore cost little until one is needed.'],
    'rules': ['Rules file', 'Standing instructions an agent reads at every start, such as CLAUDE.md or AGENTS.md. They load in full each time, so every line has a cost. hi.ai flags rules that contradict each other.'],
    'tool-server': ['Tool server (MCP)', 'A program that gives an agent extra tools through the Model Context Protocol. Each server adds its tool descriptions to the start load, whether the tools are used or not.'],
    'rag': ['Retrieval', 'Finding the few notes, files or skills that matter for a task and putting only those into the prompt (retrieval augmented generation). The agent then works from facts about your project instead of guessing, and the prompt stays small.'],
    'graph-prompting': ['Graph prompting', 'Splitting work into steps wired as a graph instead of one long prompt. Each step (node) has one job and can use its own model: a builder drafts, a critic reviews, a gate decides. Results become easier to check, failures show where they happen, and cheap models can do the simple steps.'],
    'node': ['Node', 'One step in a graph: a prompt for a model or an agent, a tool call, or a check. Its input is the output of the nodes wired into it.'],
    'gate': ['Gate', 'A node that decides whether the work passes or goes back for another round, based on a score or a test. It turns "looks fine" into a rule.'],
    'rag': ['RAG', 'Retrieval augmented generation. Before the model answers, the system searches your own material, puts the best matching passages into the context, and the model answers from them. Answers can name their source and stay current without retraining the model. The brain and the research engine both work this way.'],
    'embedding': ['Embedding', 'A list of numbers that stands for the meaning of a text. Texts with a similar meaning get similar numbers, so a search finds the right note even when it uses other words. hi.ai computes them with a small model on this computer.'],
    'vault': ['Vault', 'The folder of Markdown notes that is the brain\'s source of truth. It is a git repository, so every approved change is kept and can be undone.'],
    'tiers': ['L0, L1, L2', 'Three sizes of the same note: L0 is one line (abstract), L1 an overview, L2 the full text. The prompt carries L0 and L1 of the matching notes, and the agent reads L2 on demand with hi-ai brain read. That saves most of the tokens.'],
    'openviking': ['OpenViking', 'An open source context database (AGPL licence) that serves the vault with the three sizes and search by meaning. It runs on this computer, and hi.ai starts it when it starts. The vault stays the truth: hi.ai copies the notes there.'],
    // Licences and repo addresses checked on 14 Nov 2026 via gh api repos/OWNER/REPO (all Apache-2.0, not archived).
    'memory-layers': [
      'Other memory layers',
      'Other open source memory systems for agents. hi.ai does not need them: its memory is the vault with its three sizes.\n' +
        'Zep / Graphiti: builds real-time knowledge graphs for AI agents (Apache-2.0, https://github.com/getzep/graphiti).\n' +
        'Mem0: memory layer that stores and recalls persistent context for AI agents (Apache-2.0, https://github.com/mem0ai/mem0).\n' +
        'Letta: stateful agent server with memory blocks that agents update over time (Apache-2.0, https://github.com/letta-ai/letta).\n' +
        'Cognee: builds graph and vector memory for agents from documents and conversations (Apache-2.0, https://github.com/topoteretes/cognee).',
    ],
    'proposal': ['Proposal', 'A change to a note that an agent suggests. It waits for your yes; only then is it written to the vault and committed. Agents never write the brain directly.'],
    'worktree': ['Worktree', 'A second working copy of a git repository on its own branch. Each task runs in its own worktree, so agents never overwrite each other or your files, and you review the changes before they are merged.'],
    'code-graph': ['Code graph', 'A map of a codebase: its functions and classes and which one calls which. An agent asks the map where something lives instead of reading every file, which saves time and tokens on large projects.'],
    'deep-research': ['Deep research', 'A research run in stages instead of one answer: plan the questions, search the web, fetch and keep each page, cut it into passages, write claims, check each claim against its passage, search for counter evidence, then write the report. Every claim links to the passage it rests on.'],
    'claim-check': ['Claim check', 'The judge model reads a claim next to the stored passage it cites and marks it supported, partly supported or not supported. A claim without a source is listed as not checked.'],
    'judge': ['Judge', 'The model that plans the research questions, writes and checks the claims, and writes the report. It needs strong reasoning; set it on the Setup page under Reports and research.'],
    'search-agent': ['Search agent', 'An agent with a web search tool that collects pages for each research question. Fresh, broad search results matter more for research quality than anything else. Set it on the Setup page under Web search.'],
    'recipe': ['Recipe', 'A saved choice of which start load parts are on. It is a JSON Canvas file, so Obsidian opens it too.'],
    'local-model': ['Local model', 'A model that runs on your own computer through a model server such as Ollama or llama.cpp. Nothing leaves the computer and there is no bill per call; the graphics card memory decides how large a model fits.'],
    'quantization': ['4-bit', 'Model weights stored with fewer bits so a model needs far less memory, at a small cost in quality. At 4-bit a model needs about 0.6 GB per billion parameters.'],
    'openai-api': ['OpenAI compatible API', 'The common way to talk to a model server: the same requests work with local servers and most paid providers. hi.ai uses it for every model you add under Models.'],
    'mesh': ['Private mesh network', 'An encrypted network between your own devices, such as this computer and your phone, that works from anywhere. The phone link uses it, so the board is never open to the internet.'],
    'git': ['Git and host', 'Git tracks the history of changes in a folder. A git host (such as GitHub, GitLab, Gitea or Forgejo) holds a copy of that repository on a server so you can back it up and collaborate.'],
    'ssh-key': ['SSH key', 'A pair of files on your computer used to prove who you are to a git host without typing a password. You keep the private key on this computer and paste the public key (.pub) at the host.'],
    'working-mode': ['Working mode', 'The mode an agent starts in: as usual, plan (reads and plans, changes nothing), build (may edit files; asks before other risky actions) or review (read only, for checking someone\'s work). Agents without a start flag open as usual and say why.'],
  };

  const PAGES = {
    '/projects': {
      what: 'A project is a name and the folder its code lives in. The one you pick here or in the title bar sets what the board shows and where a new task starts.',
      why: 'Agents do better work with a clear scope. Switching projects keeps tasks, folders and reviews apart, so work on one app never mixes with another.',
      how: ['Pick a project in the title bar; the board shows only its tasks.', 'Create a project with a name and a folder; a folder that does not exist yet is made.', 'Add a code folder found on this computer with one click. Remove forgets the entry only; files and tasks stay.'],
      try: 'Switch to a project in the title bar, then open the Board: it now shows that project\'s tasks.',
      terms: ['worktree', 'agent'],
    },
    '/idea': {
      what: 'Your workspace. Your agent (Claude Code, agy, Hermes or a plain shell) runs in a terminal on this page, and hi.ai writes the prompts you send it.',
      why: 'An agent does better work with a clear prompt and only the context that matters. Here you see that context as a graph, switch parts off, and watch what every turn of the session costs.',
      how: [
        'Pick a start mode (as usual, plan, build or review) and open an agent with one click. It starts in the project folder, like in your own terminal, and also shows on the Board.',
        'Click Write or speak on a terminal pane, then type or speak your idea. hi.ai searches your brain notes, skills, repos and code graph, and a model writes the prompt. Each part shows its tokens; click one to leave it out.',
        'Send puts the prompt into the focused terminal; Copy takes it anywhere else. Still in the terminal itself: the agent\'s own menus and pickers, free text answers to its questions, and long back and forth. Write or speak in Your idea for the rest.',
      ],
      try: 'Pick plan, open claude, write or speak one sentence about a small change, press Write the prompt, then Send.',
      terms: ['working-mode', 'skill', 'token', 'rag', 'agent'],
    },
    '/board': {
      what: 'The task board for your agents. Each card is one task with its own live terminal, from waiting to running to review.',
      why: 'Several agents can work at once without getting in each other\'s way: each task has its own worktree, and nothing reaches your branch until you have reviewed the changes.',
      how: ['Add a task with a prompt and a folder.', 'Start it: the agent runs in its terminal, in its own copy of the repo. Its questions appear on the card.', 'Review the changes, then merge or discard them.', 'Switch to Tasks to see pending and done cards, edit or remove waiting tasks, and send step changes to a running session.'],
      try: 'Add a small task, such as "add one line to the README", start it, and watch the agent work in the terminal.',
      terms: ['worktree', 'agent', 'mesh'],
    },
    '/': {
      what: 'Graph Canvas sends one prompt through several steps and shows what each step adds, its tokens and its time.',
      why: 'This is graph prompting. A separate critic catches mistakes the writer misses, a gate makes "good enough" a rule, and simple steps can run on cheap models.',
      how: ['The builder writes a first answer.', 'The critic reviews it and gives a score with reasons.', 'The gate passes the work or sends it back for another round.'],
      try: 'Press Run and open each step in turn: compare what went in with what came out.',
      terms: ['graph-prompting', 'node', 'gate', 'model'],
    },
    '/research': {
      what: 'Deep research: a question becomes a report in which every claim links to the page it comes from and is checked against it. You can also paste or pick a report from another tool to check and keep.',
      why: 'A chat answer can sound certain and still be wrong. Here you see which claims are backed, which only partly, and which have no source, and the counter search looks for evidence against them.',
      how: ['The judge plans the questions; the search agent finds pages for each one.', 'hi.ai fetches and keeps every page and cuts it into passages.', 'Claims are written, checked against their passages and challenged by a counter search, then the report is written. A stopped run resumes where it stopped.'],
      try: 'Ask a question you already know the answer to at Standard depth, then compare the marks on each claim with what you know. Deep reads 30 sources and takes longer.',
      terms: ['deep-research', 'rag', 'claim-check', 'judge', 'search-agent'],
    },
    '/reports': {
      what: 'Check any report: hi.ai fetches every source it cites, finds the passage, and marks each claim.',
      why: 'Reports written by AI, including those from web sites, often cite pages that do not say what the claim says. The check shows it line by line.',
      how: ['Paste a report with its links, or open one made here.', 'hi.ai fetches each source once and keeps a copy.', 'The judge marks each claim; claims without a source are listed as not checked.'],
      try: 'Paste a report with links from another AI tool and press Check.',
      terms: ['claim-check', 'judge', 'rag'],
    },
    '/seat': {
      what: 'Where you choose how to research: on a site in your own browser, with your own key, or with a model on this computer.',
      why: 'Web research sites search well but rarely prove their claims. hi.ai\'s own engine shows every page it read. Pick the way you have the means for; the sources are checked either way.',
      how: ['Pick one of the three ways. hi.ai remembers it.', 'In your browser: write the question, open the site, copy the answer and paste it here.', 'With a key or a model on this computer: set the model up in Setup, then research on the Research page.'],
      try: 'Pick "In my own browser", ask a short factual question, paste the answer back, and see which of its sources hold.',
      terms: ['claim-check', 'deep-research'],
    },
    '/brain': {
      what: 'The shared memory of all your agents: Markdown notes in a vault, served in three sizes and searched by meaning.',
      why: 'Agents forget everything between sessions. The brain gives them your decisions, maps and rules, and the three sizes keep the cost low: the saving figure below shows how much.',
      how: ['An agent scans the one line summaries, opens an overview, and reads the full text only when it needs it.', 'OpenViking finds notes by meaning, so other words for the same thing still match.', 'An agent can only propose a change. Your yes writes it and commits it to git.'],
      try: 'Type a topic into Ask the brain below, in other words than your notes use. The matches are what an agent would read first.',
      terms: ['rag', 'tiers', 'openviking', 'memory-layers', 'embedding', 'vault', 'proposal'],
    },
    '/code': {
      what: 'A map of your code: its functions and which one calls which, so an agent can find its way without reading every file.',
      why: 'On large projects most of an agent\'s tokens go into reading files to find things. A map answers "where is this used?" in one step.',
      how: ['Index a repository once; the map updates as the code changes.', 'Ask a question in plain words or by name.', 'Agents use the same map through their tools.'],
      try: 'Index one of your repos, then ask where a function you know is called.',
      terms: ['code-graph', 'tool-server', 'token'],
    },
    '/agents': {
      what: 'Your agents and models: what each entry runs, how to add or change it, how fast it answers, and what a call costs.',
      why: 'Each entry shows the agent\'s real name and the model id it gets. The cheapest agent that can do the job is the right one, and these figures come from real calls.',
      how: ['Add an agent from the catalogue or by hand, set its model flag and models (blank runs the agent\'s own default), or remove one.', 'Every change writes agents.json safely after keeping one copy from before the first edit, and shows across every page on its next load.', 'Every call hi.ai makes is logged without the prompt text; seconds and tokens are the median of the last 20 calls.'],
      try: 'Add an agent or a model above, then check Setup or Cockpit to see it there too.',
      terms: ['agent', 'model', 'token'],
    },
    '/budget': {
      what: 'Start load shows what your agent reads before you type a word, part by part, with the tokens each part costs.',
      why: 'This is watching the context. Every token loaded at the start is paid for again on every turn and competes for the model\'s attention. Cutting what does not help makes sessions cheaper and answers sharper.',
      how: ['hi.ai reads the log of your last agent session.', 'It splits the start load into its parts: system prompt, rules files, skills, tool servers and memory.', 'Long sessions cost more per step, because each step sends the whole conversation again.'],
      try: 'Find the largest part and ask whether every session really needs it. Then try leaving it out under Skills & Hooks.',
      terms: ['start-load', 'context', 'skill', 'rules', 'tool-server', 'token'],
    },
    '/checker': {
      what: 'The Checker runs code checks over your agents\' setup and lists each finding with its proof.',
      why: 'Rules and skills that are too long, skills that read alike, missing folders and tools that do not answer make an agent load the wrong thing or nothing. Code finds them for free; you decide if each one matters.',
      how: ['It reads the start load of your last session, your rules files and skills, the description overlap between skills, each agent\'s skills folder, and the tools and keys hi.ai checks.', 'Each finding shows a file, a count or a log line, and a yes or no for you.', 'A judge model is optional and off.'],
      try: 'Open a finding, read its proof, and answer yes or no.',
      terms: ['start-load', 'skill', 'rules'],
    },
    '/canvas': {
      what: 'An agent picker with the rules file, skills folder and hooks file your agent uses, plus project rules, skills and what starts a session.',
      why: 'Each CLI agent reads different folders and files, and not every agent has hooks. Every turn also pays for start load, so knowing where rules, skills and switches live stops wasted tokens and misplaced rules.',
      how: ['Pick an agent at the top to see the paths it reads and copy them, or see where to add a missing path.', 'Switch rules and hooks below: agents without hooks still get the git leak-guard hook. Edit the rules file your picked agent reads and link skills between folders.', 'On the start-load graph, click a part to switch plugins, tool servers or core tools off for Claude Code terminals hi.ai opens, and save switches as a recipe.'],
      try: 'Pick an agent at the top and switch to another one to see its paths, rules file and hooks.',
      terms: ['start-load', 'recipe', 'skill', 'tool-server'],
    },
    '/setup': {
      what: 'Checks that this computer has what hi.ai needs, and connects your agents and models to the jobs they do.',
      why: 'Each job needs a different strength. A fast, cheap model is enough for the idea box; research needs strong reasoning and an agent that searches the web. Picking well here sets the quality and cost of everything else.',
      how: ['First pick your system: Linux. Install commands follow it.', 'Get started: pick subscription agents, API keys or local models, and follow its three steps.', 'Models adds a model from a server on this computer or a paid API; Connections picks the agent and model for each job.', 'The check lists each tool as ok, to check or missing, each with a fix. Extras such as the brain server and dictation are optional.'],
      try: 'Open Connections and see which agent does research. Press Check again after any change.',
      terms: ['agent', 'model', 'local-model', 'quantization', 'openai-api', 'judge', 'search-agent', 'openviking', 'git', 'ssh-key'],
    },
    '/turn': {
      what: 'Collects everything that waits for your answer, review or setup across Plan & Board, Brain, Setup and agent usage limits.',
      why: 'Lets you see what blocks progress in one list without checking four separate pages.',
      how: ['Items are sorted from most urgent (questions and waiting agents) to failed checks, setup gaps, usage limits, reviews and brain proposals.', 'Click any row button to open the page or card where the decision is made.'],
      try: 'Check the count badge in the menu from any page, then open Your turn to clear the top item.',
      terms: ['agent', 'worktree', 'proposal'],
    },
  };

  const page = PAGES[location.pathname];
  const title = document.querySelector('header.top .title');
  const main = document.querySelector('main');
  if (!title || !main) return;
  const KEY = 'hi.ai.guide';
  const read = () => { try { return localStorage.getItem(KEY) !== 'off'; } catch (e) { return true; } };
  const store = (k, v) => { try { localStorage.setItem(k, v); } catch (e) { /* private window: the choice holds for this page only */ } };
  const fetchKey = k => { try { return localStorage.getItem(k); } catch (e) { return null; } };
  const write = on => store(KEY, on ? 'on' : 'off');
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };

  const sw = el('button', 'guide-switch');
  sw.type = 'button'; sw.setAttribute('role', 'switch');
  sw.title = 'Show or hide the guide on every page';
  sw.append(el('span', 'track'), el('span', 'label', 'Guide'));
  title.append(sw);

  let card = null;
  const build = () => {
    card = el('aside', 'guide');
    card.setAttribute('aria-label', 'Guide');
    // full on the first visit of a page, one line after that; the person's own choice per page wins
    const head = el('div', 'g-head'), body = el('div', 'g-body');
    const hide = el('button', 'g-hide', 'Hide guide'); hide.type = 'button';
    hide.onclick = () => set(false);
    const more = el('button', 'g-more'); more.type = 'button'; body.id = 'guide-body'; more.setAttribute('aria-controls', body.id);
    const line = el('span', 'g-line', page.what);
    const open = o => {
      body.hidden = !o; line.hidden = o; more.textContent = o ? 'Less' : 'More';
      more.setAttribute('aria-expanded', String(o)); card.classList.toggle('short', !o);
    };
    more.onclick = () => { const o = body.hidden; open(o); store('hi.ai.guide.open' + location.pathname, o ? '1' : '0'); };
    head.append(el('span', 'g-label', 'guide'), line, more, hide);
    const grid = el('div', 'g-grid');
    for (const [h, t] of [['What it is', page.what], ['Why it matters', page.why]]) {
      const s = el('section'); s.append(el('h3', null, h), el('p', null, t)); grid.append(s);
    }
    const how = el('section', 'g-how'); const ol = el('ol');
    page.how.forEach(t => ol.append(el('li', null, t)));
    how.append(el('h3', null, 'How it works'), ol);
    const tr = el('p', 'g-try'); tr.append(el('b', null, 'Try it'), document.createTextNode(page.try));
    const terms = el('div', 'g-terms'), def = el('div', 'g-def');
    def.hidden = true; def.setAttribute('aria-live', 'polite');
    terms.append(el('span', 'g-tl', 'Terms'));
    const show = (k, b) => {
      const open = b.getAttribute('aria-expanded') === 'true';
      terms.querySelectorAll('button').forEach(x => x.setAttribute('aria-expanded', 'false'));
      if (open) { def.hidden = true; return; }
      b.setAttribute('aria-expanded', 'true');
      def.replaceChildren(el('b', null, TERMS[k][0]), el('p', null, TERMS[k][1]));
      def.hidden = false;
    };
    page.terms.forEach(k => {
      const b = el('button', 'term', TERMS[k][0]); b.type = 'button';
      b.setAttribute('aria-expanded', 'false'); b.onclick = () => show(k, b); terms.append(b);
    });
    const all = el('details', 'g-all'); all.append(el('summary', null, 'All terms'));
    const dl = el('dl');
    Object.values(TERMS).sort((a, b) => a[0].localeCompare(b[0])).forEach(([n, t]) => dl.append(el('dt', null, n), el('dd', null, t)));
    all.append(dl);
    body.append(grid, how, tr, terms, def, all);
    card.append(head, body);
    const mine = fetchKey('hi.ai.guide.open' + location.pathname), seen = fetchKey('hi.ai.guide.seen' + location.pathname);
    open(mine ? mine === '1' : !seen);
    store('hi.ai.guide.seen' + location.pathname, '1');
    const after = main.querySelector('.purpose') || main.querySelector('.sig');
    after ? after.after(card) : main.prepend(card);
  };
  const set = on => {
    sw.setAttribute('aria-checked', String(on));
    write(on);
    document.documentElement.dataset.guide = on ? 'on' : 'off';
    if (!page) return;
    if (on && !card) build();
    if (card) card.hidden = !on;
  };
  sw.onclick = () => set(sw.getAttribute('aria-checked') !== 'true');
  set(read());
})();
