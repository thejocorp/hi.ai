// The guide: one card under each page's title with three parts, What, Why and How, then one thing to try, a few tips
// about working with agents, and the terms the page uses. The dragon switch (Pro Mode) in the title bar turns every guide off at once (the guide cards, the first run welcome, the calm cards, the model and dependency tips) and back on, on every page; the choice stays in this browser.
// Storage is the old Guide key: 'off' means Pro Mode is on, so a choice made with the old switch still holds.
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
    'deep-research': ['Deep research', 'A long, sourced answer that a research tool makes by searching and reading many pages. hi.ai does not make one for you; it keeps the ones you made elsewhere and files them by project.'],
    'claim-check': ['Claim check', 'The judge model reads a claim next to the stored passage it cites and marks it supported, partly supported or not supported. A claim without a source is listed as not checked.'],
    'judge': ['Judge', 'The model that reads a claim next to the stored passage it cites and marks it supported, partly supported, contradicted or not checked. It needs strong reasoning; set it on the Setup page under Reports.'],
    'recipe': ['Recipe', 'A saved choice of which start load parts are on. It is a JSON Canvas file, so Obsidian opens it too.'],
    'local-model': ['Local model', 'A model that runs on your own computer through a model server such as Ollama or llama.cpp. Nothing leaves the computer and there is no bill per call; the graphics card memory decides how large a model fits.'],
    'quantization': ['4-bit', 'Model weights stored with fewer bits so a model needs far less memory, at a small cost in quality. At 4-bit a model needs about 0.6 GB per billion parameters.'],
    'openai-api': ['OpenAI compatible API', 'The common way to talk to a model server: the same requests work with local servers and most paid providers. hi.ai uses it for every model you add under Models.'],
    'mesh': ['Private mesh network', 'An encrypted network between your own devices, such as this computer and your phone, that works from anywhere. The phone link uses it, so the board is never open to the internet.'],
    'git': ['Git and host', 'Git tracks the history of changes in a folder. A git host (such as GitHub, GitLab, Gitea or Forgejo) holds a copy of that repository on a server so you can back it up and collaborate.'],
    'ssh-key': ['SSH key', 'A pair of files on your computer used to prove who you are to a git host without typing a password. You keep the private key on this computer and paste the public key (.pub) at the host.'],
    'working-mode': ['Working mode', 'The mode an agent starts in: Standard, plan (reads and plans, changes nothing), build (may edit files; asks before other risky actions) or review (read only, for checking someone\'s work). Agents without a start flag open in their standard way and say why.'],
  };

  // One entry per page. what / why / how are the three parts of the card. how lines read "Control: what it does and when
  // to use it", each control named as it shows on the page. tips are short habits for working with AI agents.
  const PAGES = {
    '/projects': {
      what: 'The list of your projects. A project is a name and the folder its code lives in.',
      why: 'Every task, terminal and review belongs to one project, so work on one app never mixes with another.',
      how: [
        'Project picker in the title bar: choose the project you work on now. Open tasks, the Board and new terminals follow it.',
        'New project: type a name and a folder, then press Create project. A folder that does not exist yet is made. The check command is optional: it is what a task runs to prove its work, for example cargo test.',
        'Code folders on this computer: folders with a git repo that are not projects yet. One click adds one.',
        'Remove: forgets the project only. Its files and tasks stay.',
        'Save roles and Automatic rounds: on a project you can pick which agent writes the brief and which one builds. Use them once you work with two agents.',
        'Test set: a few tasks you run again after you change rules or skills. Runs shows the results, and Show side by side compares two runs.',
      ],
      try: 'Create a project for a folder you work in, then pick it in the title bar.',
      tips: ['One project per codebase. Agents work better with a small, clear scope than with a whole home folder.'],
      terms: ['worktree', 'agent'],
    },
    '/turn': {
      what: 'One list of everything that waits for you: questions from agents, finished work to review, failed checks, setup gaps and notes to approve.',
      why: 'Agents stop and wait when they need you. Here you see all of it in one place instead of opening every page.',
      how: [
        'The list: the most urgent rows come first. An agent that asks a question or waits for you is at the top, then failed checks, setup gaps, usage limits, reviews and notes the brain proposes.',
        'The button on a row: opens the page or card where that item is decided. Answer there and the row disappears.',
        'The number in the menu: how many rows wait. It shows on every page.',
      ],
      try: 'Open this page after a break and clear the top row first.',
      tips: ['Answer an agent that waits before you start new work. A stopped agent costs nothing, but it also does nothing.'],
      terms: ['agent', 'worktree', 'proposal'],
    },
    '/idea': {
      what: 'Your workspace. Open one or more agents in terminals here, write what you want in your own words, and send it.',
      why: 'One window for all your agents. hi.ai helps you write a clear prompt with only the context that matters, and shows what every turn costs.',
      how: [
        'The open row: one button per agent that is set up. A click starts it in the project folder, like in your own terminal. Press it again for a second terminal.',
        'Start as: Standard starts the agent the usual way. Plan reads and plans and changes nothing. Build may edit files and asks before risky steps. Review only reads, to check someone else\'s work. Choose before you open the agent. Not every agent supports every mode, and hi.ai says so under the row.',
        'The tabs: each terminal is a tab. The x on a tab ends that terminal and closes it. Split shows a second terminal beside the first. Stop ends the agent\'s work in the focused terminal. Open on the board shows the same task on the Board.',
        'Plan, Compact and Context: Plan types the agent\'s plan command. Compact makes it sum up the conversation to free space. Context shows how many tokens the session holds now.',
        'Side question and Ask: ask something on the side without filling the main conversation. Interrupt stops the turn that runs now and keeps the session open.',
        'Lesson for AGENTS.md: asks the agent which one line would have prevented its mistake today. You see the line and decide if it goes into the rules file.',
        'Review session: another agent reads what changed in this folder and lists its findings below. Nothing is merged.',
        'Mark: your context target in percent. The bar turns red past it, a sign to compact or start fresh.',
        'Your idea and Write the prompt: write what you want, then press the button. hi.ai adds the notes, skills and code that matter. The microphone icon dictates instead of typing.',
        'The prompt and its context: click a part to leave it out and save tokens. Send types the prompt into the focused terminal. Copy takes it anywhere else. Make a card puts it on the Board as a task.',
        'Plan, slice, verify: Ask for a plan, Check the plan with another agent, then Add a slice for each step. A slice is done when its check command passes.',
        'Tokens of the session: what the session loaded at the start and what each turn added.',
      ],
      try: 'Choose Plan, open an agent, write one sentence about a small change, press Write the prompt, then Send.',
      tips: [
        'Give an agent one clear goal at a time. Two goals in one prompt make both worse.',
        'Compact before the context fills, not after the agent starts forgetting.',
        'Let a second agent review the work of the first. A fresh reader finds what the writer missed.',
      ],
      terms: ['working-mode', 'context', 'token', 'skill', 'rag', 'agent'],
    },
    '/board': {
      what: 'A board of tasks for your agents. A card moves from Backlog through Running to Review and Done, and each task works in its own copy of your folder.',
      why: 'Several agents work at once without touching each other\'s files, and nothing reaches your own branch until you have read the change and merged it.',
      how: [
        'Board and Tasks: Board shows the cards in columns. Switch to Tasks to see pending and done cards, edit or remove waiting ones and send a step change to a running session.',
        'New task: describe the job in the Task box. Add picture or file attaches a screenshot or a document. The microphone icon dictates.',
        'Agent and model, Start as, Folder: choose who works, how it starts (Standard, plan, build or review) and where. Leave Folder empty for the project folder.',
        'Add task: puts the card in Backlog.',
        'Start: runs the agent in its own copy of the repo. Its questions show on the card. Context ready marks a card whose notes are written. Stop ends a running task.',
        'Run check: runs the project\'s check command. If it fails, Send to the agent hands the failure back for another round.',
        'Review session: a second agent reads the change and lists findings. Nothing is merged.',
        'Merge: puts the change into your branch. Done files the card. Run again starts it once more. Remove deletes the card.',
      ],
      try: 'Add a small task, for example "add one line to the README", press Start, and watch the agent work in its terminal.',
      tips: [
        'Plan first on big changes: run a task in plan mode, read the plan, then run a second task in build mode.',
        'Keep tasks small. A change you can review in two minutes is a change you will actually review.',
      ],
      terms: ['worktree', 'agent', 'working-mode', 'mesh'],
    },
    '/': {
      what: 'Graph Canvas runs one task through a chain of steps instead of one prompt, and shows each step as it works: what it got, what it wrote and how long it took. The chain here scopes the task into three questions, answers them side by side, writes the answer, checks it and sends it back if the score is too low.',
      why: 'A single prompt is one try. A chain gives a writer, a reviewer and a gate with a pass mark, so a weak answer is caught and redone. You see why an answer is good, and cheap steps can run on cheap models.',
      how: [
        'Task box: type what the graph should work on. Press the sparkle icon inside to have it reworded.',
        'Run: starts the chain. Press it again for another task. It is off while a run is in progress.',
        'The graph: the step that works now is lit and finished steps are filled. An arrow marked retry means the gate sent the work back. A number like x2 counts the rounds.',
        'Steps on the right: every step in order, with what went in and what came out. Open one and compare.',
        'The line under the graph: the state, the number of rounds and the seconds.',
      ],
      try: 'Type a question you want a sourced answer to, press Run, then open the Checker step and read its score.',
      tips: ['Split a big job into steps that each have one job. A step that only reviews is better at it than a step that also writes.'],
      terms: ['graph-prompting', 'node', 'gate', 'model'],
    },
    '/research': {
      what: 'Your research library. Add a research you made elsewhere, with any research tool, or run one through your own provider key, and hi.ai files it by project.',
      why: 'A research is worth keeping where your agents can use it. Every agent of the project gets a short index of its researches, so none of them starts from zero.',
      how: [
        'Title, Project, Where it came from, Date: describe the research. Choose All projects if every project should see it.',
        'The text box and Pick a file: paste the text, or pick a .md or .txt file.',
        'Keep: saves it as a Markdown note in your vault under research/ and adds it to the brain.',
        'Your research: the list of what you kept, by project.',
        'What the agents see: the index each agent of the project gets, with title, one line and path. The agent reads the full text only when it needs it.',
      ],
      try: 'Paste one research you already have, name its project and press Keep. Then ask an agent of that project about it.',
      tips: ['Keep the source and the date. A research without a source cannot be checked, and old ones go stale.'],
      terms: ['deep-research', 'vault'],
    },
    '/reports': {
      what: 'A report checker. Paste a report with its links and hi.ai looks up each source and marks, claim by claim, whether the source really says it.',
      why: 'Reports written by AI often cite pages that do not say what the claim says. This shows it line by line, before you rely on the report.',
      how: [
        'The box and Pick a file: paste the report with its links, or pick a .md or .txt file.',
        'Check: fetches each source once, keeps a copy and has the judge mark every claim. Claims without a source are listed as not checked.',
        'Progress and Result: follow the check, then read each claim with the passage it was compared to.',
        'Earlier checks: reopen a result you have run before.',
      ],
      try: 'Paste a report with links from any AI tool and press Check.',
      tips: ['Never forward a report an AI wrote without checking its sources. Ask the agent for links to the exact page, not just the site.'],
      terms: ['claim-check', 'judge', 'rag'],
    },
    '/brain': {
      what: 'The shared notes of all your agents. They are Markdown files in a folder (the vault), kept in git, which agents can search and read.',
      why: 'Agents forget everything when a session ends. The brain holds your decisions, maps and rules, so every new session starts informed. Each note comes in three sizes, so an agent reads one line first and the full text only when needed. That saves tokens.',
      how: [
        'Vault: where the notes live on this computer.',
        'Agents and Connect agents to the brain: an agent reads the brain only when it has the skill that tells it to. This links that skill into the agent\'s own skills folder.',
        'Ask the brain and Search: the same search an agent runs. Type a topic in your own words. The hits are what an agent would read first.',
        'Proposals: an agent can suggest a note or a change. Yes, apply writes and commits it. No drops it. Nothing is written without your yes.',
        'Notes: every note with its one line and the tokens of its three sizes, L0 (one line), L1 (overview) and L2 (full text). Click a size to open it.',
        'Recent reads: what agents read lately.',
      ],
      try: 'Search for a decision you made, in other words than the note uses. A hit means an agent would find it too.',
      tips: [
        'Write a decision down once, in the brain. Do not repeat it in every prompt.',
        'Keep notes short and one idea each. A short note costs little and gets read.',
      ],
      terms: ['vault', 'tiers', 'rag', 'embedding', 'proposal', 'openviking', 'memory-layers'],
    },
    '/code': {
      what: 'A map of one code folder: its functions and which one calls which. You index a folder once and then ask where a function is used.',
      why: 'On a large project an agent spends most of its tokens reading files to find things. A map answers "where is this used?" in one step, so it reads less and finds more.',
      how: [
        'Repo and Index: type the folder of a repository and press Index. Run it again after big changes.',
        'Where is this used and Ask: type a function name and press Ask. You get the places that call it.',
        'Agents use the same map through their tools, so you do not have to ask for them.',
      ],
      try: 'Index one of your repos, then ask where a function you know is called.',
      tips: ['Before you let an agent change a function, ask where it is used. The list shows how far the change reaches.'],
      terms: ['code-graph', 'tool-server', 'token'],
    },
    '/budget': {
      what: 'Start load: everything your agent reads before you type a word, part by part, with the tokens each part costs. It is read from the log of your last session.',
      why: 'Every token loaded at the start is paid again on every turn and takes attention from your task. Cutting what does not help makes sessions cheaper and answers sharper.',
      how: [
        'Start load of your last session: the total and the biggest parts.',
        'What it is made of: system prompt, rules files, skills, tool servers and memory, each with its tokens. Find the largest one and ask if every session needs it.',
        'How your sessions ran, last 30 days: calls and tokens. Each call sends the whole conversation again, so each step of a long session costs more than the one before.',
        'Start load of the last sessions: one bar per session, to see whether the start load grows.',
        'Rules that disagree: two rules files that say opposite things. The agent follows one of them by chance. Fix the pair.',
        'To switch a part off, use Skills & Hooks.',
      ],
      try: 'Find the largest part and ask whether every session really needs it.',
      tips: ['Start a fresh session for a new topic. The old conversation costs tokens on every turn and may confuse the agent.'],
      terms: ['start-load', 'context', 'skill', 'rules', 'tool-server', 'token'],
    },
    '/checker': {
      what: 'The Checker looks over your agents\' setup with plain code, no model, and lists what looks wrong. Each finding shows its proof, such as a file, a count or a line from the log. You answer: is it a real problem, yes or no.',
      why: 'Rules that are too long, skills that read alike, missing folders and tools that do not answer make an agent load the wrong thing or nothing. The Checker finds them for free and you decide which ones matter.',
      how: [
        'Check again: runs all checks anew. Run it after you change rules, skills or tools.',
        'The result line: how many errors, things to look at, ok and notes.',
        'The groups: what each agent loads at start, rules files and skills, skills that read alike, agent places, how a session grew, tools and keys.',
        'Yes and No, fine: your answer on a finding. Your answer is saved. Press it again to take it back.',
        'Judge model: optional and off. When you pick one in Setup, Ask the judge appears on a finding. It never answers without quoting the proof.',
      ],
      try: 'Open a finding, read its proof and press Yes or No, fine.',
      tips: ['Check the setup now and then. Agents get worse quietly when rules and skills pile up.'],
      terms: ['start-load', 'skill', 'rules', 'judge'],
    },
    '/canvas': {
      what: 'The files that steer your agent: its rules file, its skills and its hooks. Pick an agent at the top and this page shows where it reads them, what its next terminal starts with, and lets you edit rules and add skills.',
      why: 'Each agent reads different files, and not every agent has hooks. Rules and skills decide how well an agent works, and each one costs tokens in every session. Here you keep the useful ones and drop the rest.',
      how: [
        'Agent: pick an agent at the top to see its rules file, skills folder and hooks file.',
        'The next terminal starts with: the start load of the next terminal. Switch everything on resets the switches. Save as a recipe stores them as a file, and Load a recipe brings one back.',
        'Parts, measured in your last session: click a part to see what it is. Switch plugins, tool servers or core tools off for the terminals hi.ai starts. Dashed parts are off.',
        'Where a rule lives: the same rule is strong as a hook and weak as a plain line in a rules file.',
        'Rules for this project: switch a rule on or off. You see the exact change first. Yes, write it applies it and Cancel drops it. Agents without hooks still get the git leak-guard hook.',
        'Rules and skills check: type in Find a skill, plugin or problem to filter. Leave it empty to see everything that needs a look, such as rules files that are too long.',
        'Project rules: edit the rules file in the box and press Save. Keep one short line per rule.',
        'Recommended skills: skills that fit this project, picked from every skill on this computer. Nothing is added until you click.',
        'Skills of every agent: which agent has which skill. A link gives an agent a skill without a copy.',
      ],
      try: 'Pick an agent at the top, then switch to another one to see how its files differ.',
      tips: [
        'Write a rule only for a mistake the agent really made. A short rules file is read, a long one is skimmed.',
        'A hook is stronger than a rule. A rule asks the agent, a hook makes it.',
      ],
      terms: ['rules', 'skill', 'start-load', 'recipe', 'tool-server'],
    },
    '/agents': {
      what: 'The coding agents you can run, and the models they use. For each entry it shows the program, the model it runs, how fast it answers and what a call costs.',
      why: 'The cheapest agent that can do a job is the right one. These figures come from your real calls, so you choose by evidence.',
      how: [
        'Your agents: the list of entries. Change the model of one, or remove it.',
        'Add from the catalogue: one click adds a known agent. More agents from the catalogue shows the rest.',
        'Add your own command: for an agent that is not in the catalogue. Give a short name and its one-shot command. The terminal command and the model flag are optional.',
        'Calls and cost: per agent and model, the number of calls, seconds, tokens and cost per call, and its usage line. Seconds and tokens are the median of the last 20 calls.',
        'Every CLI agent: what each agent is best at and how it takes a prompt. Install them in Setup.',
      ],
      try: 'Add an agent from the catalogue, then look for its open button in the Cockpit.',
      tips: [
        'Use a strong model for planning and review and a cheap one for routine edits.',
        'A model you do not set runs on the agent\'s own default.',
      ],
      terms: ['agent', 'model', 'token'],
    },
    '/requests': {
      what: 'The log of every request hi.ai sent to an agent or a model, with its state, time, tokens and error. It stays on this computer.',
      why: 'When something is slow, costly or fails, this shows which call and why.',
      how: [
        'Project, Agent and State: filter the list.',
        'Export: saves the shown rows to a file.',
        'Clear: removes the log from this computer after you confirm.',
      ],
      try: 'Filter State to the failed requests and read the error.',
      tips: ['Check the log when a bill looks high. One loop that repeats a call shows up here at once.'],
      terms: ['agent', 'token'],
    },
    '/setup': {
      what: 'Checks that this computer has what hi.ai needs, and connects your agents and models to the jobs they do.',
      why: 'Each job needs a different strength. A small, fast model is enough to reword a text. Judging a report needs a strong one. Choosing well here sets the quality and cost of everything else.',
      how: [
        'The choice: Express does the easy steps with one summary and one yes, and lists what needs you. Manual goes one step at a time. Skip for now opens the app and leaves every step open.',
        'Nine steps: This computer, Models, Brain, Harness, Helper, Voice, Git, Phone, Updates. Each says what it is, why it matters and what happens if you skip it.',
        'In Manual, Back, Skip and Next move you along. The step bar shows where you are and what is done.',
        'Models: pick subscription agents, API keys or a local model. Connections set which agent and model does which job.',
        'Voice, Git and Phone are optional and stay off until you turn them on.',
        'You can change any step later. Setup shows what is left, and the choice comes back until the steps are done.',
      ],
      try: 'Pick Manual, read the first step and press Next.',
      tips: ['Start with one agent and one model that work. Add more once you know what you need.'],
      terms: ['agent', 'model', 'local-model', 'quantization', 'openai-api', 'judge', 'git', 'ssh-key'],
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
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };

  // The switch is the dragon: the baby asleep on the book on Guided; in Dragon mode (Pro Mode, every guide gone) the tamed
  // dragon rests big in the top right corner. A real switch: its name and tip come from the deck, aria-checked says
  // Dragon mode, Space and Enter work.
  const sw = el('button', 'guide-switch');
  sw.type = 'button'; sw.setAttribute('role', 'switch');
  const picture = (cls, src, srcset) => Object.assign(el('img', cls), { src, srcset: srcset || '', alt: '', decoding: 'async' });
  const book = picture('d-book', '/dragon/book.webp', '/dragon/book-2x.webp 2x, /dragon/book-3x.webp 3x');
  const corner = el('canvas', 'dragon-corner'); // drawn in the design's colour, see paint()
  corner.width = 1100; corner.height = 689; corner.setAttribute('aria-hidden', 'true');
  sw.append(book); document.body.append(corner);
  const deck = hiaiDeck; // the S122 copy deck, from ui.js
  hiaiDeck.mark(sw, 'switch.name', 'aria-label'); hiaiDeck.mark(sw, 'switch.tip', 'title');
  sw.setAttribute('aria-label', hiaiDeck.t('switch.name', 'Dragon mode')); sw.title = hiaiDeck.t('switch.tip', 'Wake the dragon: Dragon mode hides every guide and hint and shortens the words on every page. The terminals and worktrees stay as they are.');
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
    for (const [h, t] of [['What', page.what], ['Why', page.why]]) {
      const s = el('section'); s.append(el('h3', null, h), el('p', null, t)); grid.append(s);
    }
    const how = el('section', 'g-how'); const ol = el('ol');
    page.how.forEach(t => {
      // "Control: what it does" shows the control name in bold
      const li = el('li'), i = t.indexOf(': ');
      if (i > 0 && i < 60) li.append(el('b', null, t.slice(0, i + 1)), document.createTextNode(t.slice(i + 1)));
      else li.textContent = t;
      ol.append(li);
    });
    how.append(el('h3', null, 'How'), ol);
    const tr = el('div', 'g-tryset');
    for (const [lab, txt] of [['Try it', [page.try]], ['Tip', page.tips || []]]) txt.forEach(t => { const p = el('p', 'g-try'); p.append(el('b', null, lab), document.createTextNode(t)); tr.append(p); });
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
  // on = Guided. Under the fire the mode, the words and the guide card change together.
  const swap = on => () => {
    sw.setAttribute('aria-checked', String(!on));
    deck.set(on ? 'guided' : 'dragon');
    document.documentElement.dataset.guide = on ? 'on' : 'off';
    window.dispatchEvent(new Event('hiai-guide')); // pages with their own guided path (Setup) follow without a reload
    if (!page) return;
    if (on && !card) build();
    if (card) card.hidden = !on;
  };
  // The dragon's story (Jo, 28 Nov). Waking: the book turns to smoke, the dragon decodes out of code big over the window
  // and breathes fire from its mouth, the fire (the sweep) burns the guides away, then the dragon turns back into code and
  // decodes into the corner, faint and in the design's colour. Going to sleep: the corner dragon turns to smoke, the
  // sweep brings the guides back, the baby is asleep on the book again. Reduced motion or a hidden page: the mode
  // changes at once. Clicks during the story wait for its end.
  const css = name => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  const whole = Object.assign(new Image(), { src: '/dragon/whole.webp', decoding: 'async' });
  const faint = .4; // the corner dragon lets the page show through: a part of the design, not a picture over it
  // the tamed dragon in the design's colour: the picture's light and shape, the hue of --signal
  const tinted = () => {
    if (!whole.naturalWidth || !whole.naturalHeight) return null;
    const c = el('canvas'), x = c.getContext('2d');
    c.width = whole.naturalWidth; c.height = whole.naturalHeight;
    x.drawImage(whole, 0, 0); x.globalCompositeOperation = 'color'; x.fillStyle = css('--signal'); x.fillRect(0, 0, c.width, c.height);
    x.globalCompositeOperation = 'destination-in'; x.drawImage(whole, 0, 0);
    return c;
  };
  const paint = () => {
    const t = tinted(); if (!t) return;
    const x = corner.getContext('2d');
    x.clearRect(0, 0, corner.width, corner.height);
    x.globalAlpha = faint;
    x.drawImage(t, 0, 0, corner.width, corner.height);
  };
  whole.decode().then(paint, () => {});
  addEventListener('hiai-design', () => whole.complete && paint());
  // decode: a picture appears cell by cell out of falling 0 and 1 in the design's colour, like the design change but
  // fainter; backwards it turns back into code and goes. Only the cells the picture covers become code.
  const decode = (cv, src, { out = false, ms = 1100, alpha = 1, cell = 12 } = {}) => new Promise(done => {
    const pen = cv.getContext('2d'), w = cv.width, h = cv.height, cols = Math.ceil(w / cell), rows = Math.ceil(h / cell);
    const probe = el('canvas'), px = probe.getContext('2d', { willReadFrequently: true });
    probe.width = cols; probe.height = rows; px.drawImage(src, 0, 0, cols, rows);
    const ink = px.getImageData(0, 0, cols, rows).data, sourceWidth = src.width || src.naturalWidth, sourceHeight = src.height || src.naturalHeight;
    const code = .18, cells = [];
    for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
      const i = (r * cols + c) * 4, a = ink[i + 3] / 255, lum = Math.max(ink[i], ink[i + 1], ink[i + 2]) / 255;
      const strength = a > .08 ? Math.max(a * .34, a * lum) : 0;
      cells.push({ c, r, strength, at: r / rows * .55 + Math.random() * .27, state: 0 });
    }
    const slice = p => { pen.globalAlpha = alpha; pen.drawImage(src, p.c * cell * sourceWidth / w, p.r * cell * sourceHeight / h, cell * sourceWidth / w, cell * sourceHeight / h, p.c * cell, p.r * cell, cell, cell); };
    pen.font = (cell - 1) + 'px ' + (css('--mono') || 'monospace'); pen.textBaseline = 'top'; pen.fillStyle = css('--signal');
    if (out) { pen.clearRect(0, 0, w, h); pen.globalAlpha = alpha; pen.drawImage(src, 0, 0, w, h); }
    let t0;
    const frame = now => {
      t0 = t0 || now; const t = Math.min(1, (now - t0) / ms);
      for (const p of cells) {
        const k = (out ? 1 - t : t) - p.at, phase = k < 0 ? 0 : k < code ? 1 : 2;
        if (phase === p.state && (phase !== 1 || Math.random() < .75)) continue; // a code cell changes its digit now and then
        p.state = phase; pen.clearRect(p.c * cell, p.r * cell, cell, cell);
        if (phase === 2) slice(p);
        else if (phase === 1 && p.strength > .06) { pen.globalAlpha = alpha * Math.min(1, p.strength * 2.5) * (Math.random() < .2 ? .5 : 1); pen.fillText(Math.random() < .5 ? '0' : '1', p.c * cell, p.r * cell); }
      }
      if (t < 1) return requestAnimationFrame(frame);
      pen.clearRect(0, 0, w, h); if (!out) { pen.globalAlpha = alpha; pen.drawImage(src, 0, 0, w, h); } // the whole picture once more, no cell seams
      done();
    };
    requestAnimationFrame(frame);
  });
  const shown = on => { sw.dataset.dragon = on ? 'off' : 'on'; if (on) delete corner.dataset.on; else corner.dataset.on = ''; spot(); };
  const stage = (cls, tag) => { const e = el(tag || 'img', cls); e.setAttribute('aria-hidden', 'true'); document.body.append(e); return e; };
  const box = (e, r) => Object.assign(e.style, { left: r.x + 'px', top: r.y + 'px', width: r.w + 'px', height: r.h + 'px' });
  const rect = e => { const r = e.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; };
  const run = (e, frames, ms, easing) => e.animate(frames, { duration: ms, easing: easing || 'cubic-bezier(.2,.8,.2,1)', fill: 'forwards' }).finished.catch(() => {});
  const wait = ms => new Promise(r => setTimeout(r, ms));
  const loaded = e => e.decode().catch(() => {});
  // smoke: organic multi-lobed volumetric billows in the design's ground, ink and signal colours (plus warm ember glow on wake)
  const makePuff = col => {
    const s = 96, p = el('canvas'), x = p.getContext('2d'); p.width = p.height = s;
    x.fillStyle = col; x.fillRect(0, 0, s, s);
    const img = x.getImageData(0, 0, s, s), d = img.data, h = s / 2;
    for (let y = 0; y < s; y++) for (let cx = 0; cx < s; cx++) {
      const q = Math.min(1, Math.hypot(cx - h, y - h) / h);
      d[(y * s + cx) * 4 + 3] = Math.round(255 * Math.pow(1 - q, 2.2));
    }
    x.putImageData(img, 0, 0);
    return p;
  };
  const makeCloudBank = (col, count = 4) => {
    const base = makePuff(col), s = 128;
    return Array.from({ length: count }, (_, v) => {
      const p = el('canvas'), x = p.getContext('2d'); p.width = p.height = s;
      const lobes = 8, seed = v * 2.17 + 0.6;
      for (let i = 0; i < lobes; i++) {
        const ang = (i / lobes) * Math.PI * 2 + Math.sin(seed + i * 1.9) * .45;
        const dist = (i === 0 ? 0 : 12 + ((i * 7 + v * 3) % 14));
        const rad = i === 0 ? 44 : 26 + ((i * 11 + v * 5) % 18);
        x.globalAlpha = i === 0 ? .72 : .42 + ((i + v) % 3) * .1;
        x.drawImage(base, s / 2 + Math.cos(ang) * dist - rad, s / 2 + Math.sin(ang) * dist - rad, rad * 2, rad * 2);
      }
      return p;
    });
  };
  const smoke = (r, { warm = false, ms = 1850, handoff = 620 } = {}) => {
    const cv = stage('dragon-smoke', 'canvas'), cx = cv.getContext('2d');
    if (!cx) { cv.remove(); return { ready: Promise.resolve(), done: Promise.resolve() }; }
    const dpr = Math.min(devicePixelRatio || 1, 2);
    cv.width = Math.round(innerWidth * dpr); cv.height = Math.round(innerHeight * dpr);
    cv.style.width = innerWidth + 'px'; cv.style.height = innerHeight + 'px';
    cx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const groundBank = makeCloudBank(css('--ground'), 4), inkBank = makeCloudBank(css('--ink'), 4), sigBank = makeCloudBank(css('--signal'), 4);
    const heat = warm ? ((hiaiDeck.palette('dragon') || {}).heat || [css('--signal')]) : [css('--signal')];
    const glowBank = makeCloudBank(heat[heat.length - 1] || css('--signal'), 3);
    const sparkPuff = makePuff(heat[0] || css('--signal'));
    const cx0 = r.x + r.w / 2, cy0 = r.y + r.h / 2, span = Math.max(r.w, 180), lift = Math.max(r.h, 150);
    const pick = arr => arr[Math.floor(Math.random() * arr.length)];
    // Layer 1: heavy body shadow + volumetric billows erupting from the dragon
    const core = Array.from({ length: 78 }, (_, i) => {
      const layer = i < 20 ? 0 : i < 60 ? 1 : 2;
      const ang = Math.random() * Math.PI * 2, spd = (.28 + Math.random() * .95) * span;
      return {
        x: cx0 + (Math.random() - .5) * r.w * .95,
        y: cy0 + (Math.random() - .5) * r.h * .85,
        vx: Math.cos(ang) * spd * (layer === 2 ? 1.25 : 1) - span * .08,
        vy: Math.sin(ang) * spd * .45 - (.42 + Math.random() * .95) * lift,
        rad: Math.max(r.w * (.28 + Math.random() * .42), 54) * (layer === 0 ? 1.18 : layer === 2 ? .86 : 1),
        sx: .88 + Math.random() * .42, sy: .76 + Math.random() * .34,
        rot: Math.random() * Math.PI * 2, vrot: (Math.random() - .5) * 1.4,
        at: Math.random() * .22, span: .62 + Math.random() * .36,
        a: layer === 0 ? .24 + Math.random() * .1 : layer === 1 ? .17 + Math.random() * .1 : .14 + Math.random() * .09,
        bank: layer === 0 ? groundBank : layer === 1 ? inkBank : (warm && Math.random() < .55 ? glowBank : sigBank),
        curl: Math.random() * 6.28, amp: 14 + Math.random() * 22
      };
    });
    // Layer 2: rolling header plumes sweeping across y = 0..135px so the whole title bar shifts smoothly under smoke
    const headerBar = Array.from({ length: 56 }, (_, i) => {
      const layer = i % 5 === 0 ? 0 : i % 4 === 0 ? 2 : 1;
      return {
        x: innerWidth * (i / 55) + (Math.random() - .5) * 64,
        y: 6 + Math.random() * 105,
        vx: -(36 + Math.random() * 165),
        vy: -12 + Math.random() * 34,
        rad: (72 + Math.random() * 82) * (layer === 0 ? 1.15 : 1),
        sx: 1.05 + Math.random() * .45, sy: .72 + Math.random() * .3,
        rot: Math.random() * Math.PI * 2, vrot: (Math.random() - .5) * 1.1,
        at: Math.random() * .2, span: .66 + Math.random() * .32,
        a: layer === 0 ? .22 + Math.random() * .08 : .14 + Math.random() * .08,
        bank: layer === 0 ? groundBank : layer === 1 ? inkBank : sigBank,
        curl: Math.random() * 6.28, amp: 10 + Math.random() * 16
      };
    });
    // Layer 3: rising glowing motes / embers spiraling through the smoke
    const motes = Array.from({ length: warm ? 34 : 18 }, () => ({
      x: cx0 + (Math.random() - .5) * r.w * 1.15,
      y: cy0 + (Math.random() - .4) * r.h * .85,
      vx: (Math.random() - .5) * span * 1.1,
      vy: -(0.7 + Math.random() * 1.4) * lift,
      rad: 2.5 + Math.random() * 5.5,
      at: .04 + Math.random() * .32, span: .45 + Math.random() * .35,
      a: warm ? .75 + Math.random() * .25 : .42 + Math.random() * .25,
      curl: Math.random() * 6.28
    }));
    const puffs = [...core, ...headerBar].map(p => ({ ...p, stamp: pick(p.bank) }));
    let resolveReady, resolveDone, handed = false, t0;
    const ready = new Promise(res => { resolveReady = res; });
    const done = new Promise(res => { resolveDone = res; });
    const frame = now => {
      t0 = t0 || now;
      const elapsed = now - t0, t = elapsed / ms;
      if (!handed && elapsed >= handoff) { handed = true; resolveReady(); }
      cx.clearRect(0, 0, innerWidth, innerHeight);
      for (const p of puffs) {
        const k = Math.min(1, Math.max(0, (t - p.at) / p.span));
        if (!k || k >= 1) continue;
        const drag = 1 - Math.pow(1 - k, 2.2);
        const fade = k < .22 ? Math.pow(k / .22, .85) : Math.pow(1 - (k - .22) / .78, 1.45);
        cx.globalAlpha = p.a * fade;
        const rad = p.rad * (0.42 + 1.38 * drag);
        const px = p.x + p.vx * drag + Math.sin(k * 4.5 + p.curl) * p.amp + Math.cos(k * 7.2 - p.curl) * (p.amp * .35);
        const py = p.y + p.vy * drag;
        cx.save();
        cx.translate(px, py);
        cx.rotate(p.rot + p.vrot * k);
        cx.scale(p.sx, p.sy);
        cx.drawImage(p.stamp, -rad, -rad, rad * 2, rad * 2);
        cx.restore();
      }
      for (const m of motes) {
        const k = Math.min(1, Math.max(0, (t - m.at) / m.span));
        if (!k || k >= 1) continue;
        cx.globalAlpha = m.a * Math.sin(Math.PI * k);
        const px = m.x + m.vx * k + Math.sin(k * 7 + m.curl) * 16;
        const py = m.y + m.vy * k;
        const mr = m.rad * (1 - k * .45);
        cx.drawImage(sparkPuff, px - mr, py - mr, mr * 2, mr * 2);
      }
      if (t < 1) requestAnimationFrame(frame);
      else { cv.remove(); if (!handed) resolveReady(); resolveDone(); }
    };
    requestAnimationFrame(frame);
    return { ready, done };
  };
  const isDarkGround = () => {
    const g = css('--ground').replace('#', '');
    if (g.length !== 6) return true;
    const n = parseInt(g, 16);
    return (0.2126 * ((n >> 16) & 255) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255)) < 110;
  };
  const vanish = e => run(e, [{ transform: 'none', filter: 'blur(0)', opacity: 1 }, { transform: 'scale(1.25) translateY(-6%)', filter: 'blur(10px)', opacity: 0 }], 750, 'ease-in');
  // strips cool dark background haze for light themes and feathers the nozzle root so the flame emerges cleanly from the throat
  const makeFlameSprite = (img, dark) => {
    const fw0 = img.naturalWidth || 900, fh0 = img.naturalHeight || 651;
    const c = el('canvas'), x = c.getContext('2d');
    if (!x) return null;
    c.width = fw0; c.height = fh0;
    x.drawImage(img, 0, 0);
    const id = x.getImageData(0, 0, fw0, fh0), d = id.data;
    for (let py = 0; py < fh0; py++) {
      for (let px = 0; px < fw0; px++) {
        const i = (py * fw0 + px) * 4, a = d[i + 3];
        if (!a) continue;
        let keep = 1;
        if (!dark) {
          const r = d[i], g = d[i + 1], b = d[i + 2];
          const lum = 0.299 * r + 0.587 * g + 0.114 * b;
          const warm = Math.max(0, r - b);
          keep = Math.min(1, Math.max(0, (lum * 0.65 + warm * 0.85 - 28) / 110));
        }
        const nx = px / fw0;
        if (nx > 0.88) {
          const t = Math.max(0, Math.min(1, (0.975 - nx) / 0.095));
          keep *= t * t * (3 - 2 * t);
        }
        d[i + 3] = Math.round(a * keep);
      }
    }
    x.putImageData(id, 0, 0);
    return c;
  };
  const wake = async land => {
    const head = stage('dragon-stage dragon-code', 'canvas');
    const from = rect(book), picture = Object.assign(new Image(), { src: '/dragon/head.webp?v=2' }), flameImg = Object.assign(new Image(), { src: '/dragon/flame-big.webp?v=2' });
    await Promise.all([picture, flameImg, whole].map(loaded));
    const dpr = Math.min(devicePixelRatio || 1, 2), w = Math.min(innerWidth * .9, innerHeight * .9 * 1100 / 821), big = { x: (innerWidth - w) / 2, y: (innerHeight - w * 821 / 1100) / 2, w, h: w * 821 / 1100 };
    box(head, big); head.width = Math.round(big.w * dpr); head.height = Math.round(big.h * dpr);
    // the roaring throat sits at (43.2% across, 49.2% down head.webp); flame-big root is feathered at (93%, 59%) and tilts -16 deg along the open jaws
    const fh = big.h * .64, fw = fh * 900 / 651, mouth = { x: big.x + big.w * .432, y: big.y + big.h * .492 };
    const rot = 'rotate(-16deg)', dark = isDarkGround();
    const flame = stage('dragon-stage', 'canvas');
    flame.width = flameImg.naturalWidth || 900; flame.height = flameImg.naturalHeight || 651;
    const sprite = makeFlameSprite(flameImg, dark), fx = flame.getContext('2d');
    if (fx) fx.drawImage(sprite || flameImg, 0, 0);
    box(flame, { x: mouth.x - fw * .93, y: mouth.y - fh * .59, w: fw, h: fh });
    Object.assign(flame.style, { transformOrigin: '93% 59%', visibility: 'hidden', mixBlendMode: dark ? 'screen' : 'normal', filter: 'contrast(1.06) saturate(1.14)' });
    // inner-throat bloom, velocity-stretched ember streaks, and rising heat-smoke wisps around the roaring jaws
    const emb = stage('dragon-embers', 'canvas'), ex = emb.getContext('2d');
    const heat = (hiaiDeck.palette(document.documentElement.dataset.design) || {}).heat || [css('--signal')];
    const sparks = [], wisps = [];
    let embEnd = false, embStop = 0, firing = false, charging = false, linger = () => {};
    if (ex) {
      emb.width = Math.round(innerWidth * dpr); emb.height = Math.round(innerHeight * dpr);
      emb.style.width = innerWidth + 'px'; emb.style.height = innerHeight + 'px';
      ex.setTransform(dpr, 0, 0, dpr, 0, 0);
      const glowPuff = makePuff(heat[heat.length - 1] || css('--signal'));
      const sparkPuff = makePuff(heat[0] || css('--signal'));
      const heatSmoke = makeCloudBank(css('--ink'), 3);
      linger = () => {
        for (let i = 0; i < 6; i++) {
          wisps.push({ x: mouth.x - i * fw * .06, y: mouth.y, vx: -fw * (.06 + Math.random() * .1), vy: -big.h * (.12 + Math.random() * .15), life: 0, max: .9 + Math.random() * .4, rad: 24 + Math.random() * 24, rot: Math.random() * 6.28, vrot: (Math.random() - .5) * 1.4, stamp: heatSmoke[i % heatSmoke.length] });
        }
      };
      const spawn = n => {
        for (let i = 0; i < n; i++) {
          const ang = (164 + Math.random() * 34) * Math.PI / 180;
          const spd = fw * (.6 + Math.random() * 1.05);
          sparks.push({ x: mouth.x - Math.random() * fw * .07, y: mouth.y + (Math.random() - .5) * big.h * .045, vx: Math.cos(ang) * spd, vy: Math.sin(ang) * spd, life: 0, max: .38 + Math.random() * .48, rad: 3.5 + Math.random() * 9.5, hot: Math.random() < .58, streak: Math.random() < .42 });
        }
        if (Math.random() < .65) {
          const dist = Math.random() * fw * .55, ang = 180 * Math.PI / 180;
          wisps.push({ x: mouth.x + Math.cos(ang) * dist, y: mouth.y - Math.random() * fh * .18, vx: -fw * (.12 + Math.random() * .2), vy: -big.h * (.14 + Math.random() * .22), life: 0, max: .75 + Math.random() * .55, rad: 28 + Math.random() * 38, rot: Math.random() * 6.28, vrot: (Math.random() - .5) * 1.6, stamp: heatSmoke[Math.floor(Math.random() * heatSmoke.length)] });
        }
      };
      let prev = performance.now();
      const loop = now => {
        const dt = Math.min(.05, (now - prev) / 1000); prev = now;
        ex.clearRect(0, 0, innerWidth, innerHeight);
        if (wisps.length) {
          ex.globalCompositeOperation = 'source-over';
          for (let i = wisps.length - 1; i >= 0; i--) {
            const w0 = wisps[i]; w0.life += dt;
            if (w0.life >= w0.max) { wisps.splice(i, 1); continue; }
            const k = w0.life / w0.max;
            w0.x += w0.vx * dt; w0.y += w0.vy * dt;
            ex.globalAlpha = .16 * Math.sin(Math.PI * k);
            const wr = w0.rad * (.5 + 1.15 * k);
            ex.save(); ex.translate(w0.x, w0.y); ex.rotate(w0.rot + w0.vrot * k);
            ex.drawImage(w0.stamp, -wr, -wr, wr * 2, wr * 2); ex.restore();
          }
        }
        if (dark) ex.globalCompositeOperation = 'lighter';
        if (charging && !firing) {
          const gr = big.w * .055;
          ex.globalAlpha = .28 + Math.random() * .16;
          ex.drawImage(glowPuff, mouth.x - gr, mouth.y - gr, gr * 2, gr * 2);
        }
        if (firing) {
          spawn(4);
          const gr = big.w * .095;
          ex.globalAlpha = .62 + Math.random() * .18;
          ex.drawImage(glowPuff, mouth.x - gr, mouth.y - gr, gr * 2, gr * 2);
        }
        for (let i = sparks.length - 1; i >= 0; i--) {
          const s = sparks[i]; s.life += dt;
          if (s.life >= s.max) { sparks.splice(i, 1); continue; }
          const k = s.life / s.max;
          s.x += s.vx * dt; s.y += s.vy * dt + (Math.random() - .52) * 30 * dt;
          ex.globalAlpha = (1 - k) * .92;
          const sr = s.rad * (1 - k * .55), puff = s.hot ? glowPuff : sparkPuff;
          if (s.streak) {
            ex.save(); ex.translate(s.x, s.y); ex.rotate(Math.atan2(s.vy, s.vx)); ex.scale(2.4, .48);
            ex.drawImage(puff, -sr, -sr, sr * 2, sr * 2); ex.restore();
          } else {
            ex.drawImage(puff, s.x - sr, s.y - sr, sr * 2, sr * 2);
          }
        }
        if (embEnd && (!embStop || now > embStop || (!sparks.length && !wisps.length))) { emb.remove(); return; }
        requestAnimationFrame(loop);
      };
      requestAnimationFrame(loop);
    }
    const sm = smoke(from, { warm: true, ms: 1900, handoff: 620 });
    await Promise.all([sm.ready, vanish(book)]);
    await decode(head, picture, { cell: Math.round(12 * dpr) });
    head.style.transformOrigin = '60% 60%';
    charging = true;
    await run(head, [{ transform: 'none' }, { transform: 'translate(1.2%,-1.2%) rotate(-1.6deg)' }], 260, 'ease-out'); // the breath in
    run(head, [{ transform: 'translate(1.2%,-1.2%) rotate(-1.6deg)' }, { transform: 'translate(-1.2%,.3%) rotate(1.1deg)' }, { transform: 'translate(-.6%,-.4%) rotate(.5deg)' }, { transform: 'none' }], 960, 'ease-in-out');
    // the fire bursts from the mouth along the jaw angle and keeps flickering while it burns
    flame.style.visibility = '';
    firing = true;
    await run(flame, [{ transform: rot + ' scale(.06,.26)', opacity: 0 }, { transform: rot + ' scale(.7,.86)', opacity: 1, offset: .38 }, { transform: rot + ' scale(1,1)', opacity: 1 }], 480, 'cubic-bezier(.3,.7,.3,1)');
    flame.animate([{ transform: rot + ' scale(1,1)' }, { transform: 'rotate(-15.2deg) scale(1.05,.94)' }, { transform: 'rotate(-17deg) scale(.97,1.05)' }, { transform: 'rotate(-15.8deg) scale(1.02,.98)' }], { duration: 260, iterations: Infinity, direction: 'alternate', easing: 'ease-in-out', composite: 'replace' });
    sw.dataset.dragon = 'on'; spot();
    const fired = deck.go('dragon', land); // the fire covers the window and burns the guides away
    await wait(700);
    firing = false; charging = false;
    linger(); // a brief curl of lingering smoke from the jaws as the flame runs out
    run(flame, [{ transform: rot + ' scale(1,1)', opacity: 1 }, { transform: rot + ' scale(.25,.42)', opacity: 0 }], 500, 'ease-in').then(() => flame.remove()); // the breath runs out, back into the mouth
    embStop = performance.now() + 750; embEnd = true;
    await Promise.all([fired, sm.done]);
    // tamed: the dragon turns back into code and decodes again, faint, in its corner
    corner.getContext('2d').clearRect(0, 0, corner.width, corner.height); corner.dataset.on = '';
    const t = tinted();
    await Promise.all([decode(head, picture, { out: true, ms: 900, cell: Math.round(12 * dpr) }), wait(350).then(() => t ? decode(corner, t, { alpha: faint, ms: 1100, cell: 14 }) : Promise.resolve())]);
    head.remove();
  };
  const sleep = async land => {
    const sm = smoke(rect(corner), { warm: false, ms: 1650, handoff: 580 });
    await Promise.all([sm.ready, vanish(corner)]);
    shown(true); corner.getAnimations().forEach(a => a.cancel()); paint();
    await deck.go('guided', land);
    await Promise.all([sm.done, run(book, [{ transform: 'scale(.5) translateY(20%)', opacity: 0, filter: 'blur(6px)' }, { transform: 'none', opacity: 1, filter: 'blur(0)' }], 650)]);
    book.getAnimations().forEach(a => a.cancel());
  };
  // The sleeping dragon can be dragged anywhere in the window; its place is kept (as a share of the window, so it stays
  // inside when the window changes size). Awake, the switch sits under the corner dragon's head.
  const where = () => { try { return JSON.parse(localStorage.getItem('hi.ai.dragon.spot')) || null; } catch { return null; } };
  const spot = () => {
    const p = sw.dataset.dragon === 'on' ? null : where();
    if (!p) { sw.style.left = sw.style.top = ''; return; }
    const rightKeep = document.documentElement.classList.contains('in-window') && (p.y * innerHeight) < 84 ? 142 : 0;
    sw.style.left = Math.max(0, Math.min(Math.max(0, innerWidth - sw.offsetWidth - rightKeep), p.x * innerWidth)) + 'px';
    sw.style.top = Math.max(0, Math.min(Math.max(0, innerHeight - sw.offsetHeight), p.y * innerHeight)) + 'px';
  };
  addEventListener('resize', spot);
  let drag = null, dragged = false;
  sw.addEventListener('pointerdown', e => { if (sw.dataset.dragon !== 'on' && e.button === 0) drag = { x: e.clientX, y: e.clientY, at: rect(sw), moving: false }; });
  sw.addEventListener('pointermove', e => {
    if (!drag) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (!drag.moving && Math.hypot(dx, dy) < 6) return; // a small wobble is still a click
    if (!drag.moving) { drag.moving = true; sw.setPointerCapture(e.pointerId); sw.dataset.dragging = ''; }
    sw.style.left = Math.max(0, Math.min(innerWidth - drag.at.w, drag.at.x + dx)) + 'px';
    sw.style.top = Math.max(0, Math.min(innerHeight - drag.at.h, drag.at.y + dy)) + 'px';
  });
  const drop = () => {
    if (drag && drag.moving) { const r = rect(sw); store('hi.ai.dragon.spot', JSON.stringify({ x: r.x / innerWidth, y: r.y / innerHeight })); dragged = true; delete sw.dataset.dragging; }
    drag = null;
  };
  sw.addEventListener('pointerup', drop); sw.addEventListener('pointercancel', drop);
  let asks = 0, playing = false;
  const set = async (on, play) => {
    const n = ++asks, land = () => n === asks && swap(on)(); // the fire's own late swap must not undo a later one
    if (!play || matchMedia('(prefers-reduced-motion: reduce)').matches || document.hidden) { shown(on); return land(); }
    playing = true;
    try { await (on ? sleep(land) : wake(land)); } finally { playing = false; document.querySelectorAll('.dragon-stage,.dragon-smoke,.dragon-embers').forEach(e => e.remove()); }
  };
  sw.onclick = () => { if (dragged) { dragged = false; return; } if (!playing) set(sw.getAttribute('aria-checked') === 'true', true); };
  set(read());
})();
