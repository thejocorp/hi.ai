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

  // The switch is the Dragon Book: the sleeping dragon on Guided, the fire breathing one in Dragon mode (Pro Mode, every guide
  // gone). A real switch: its name and tip come from the deck, aria-checked says Dragon mode, Space and Enter work.
  const sw = el('button', 'guide-switch');
  sw.type = 'button'; sw.setAttribute('role', 'switch');
  const pic = (n, alt) => {
    const p = el('picture', 'd-' + n), s = el('source'), i = el('img');
    s.type = 'image/webp'; s.srcset = `/dragon/${n}.webp 1x, /dragon/${n}-2x.webp 2x`;
    i.src = `/dragon/${n}.png`; i.srcset = `/dragon/${n}-2x.png 2x`; i.alt = ''; i.width = i.height = 44; i.decoding = 'async';
    p.append(s, i); return p;
  };
  sw.append(pic('sleeping'), pic('fire'));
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
  // on = Guided. Under the fire the mode, the words and the guide card change together; the dragon picture fades at once.
  const swap = on => () => {
    sw.setAttribute('aria-checked', String(!on));
    deck.set(on ? 'guided' : 'dragon');
    document.documentElement.dataset.guide = on ? 'on' : 'off';
    window.dispatchEvent(new Event('hiai-guide')); // pages with their own guided path (Setup) follow without a reload
    if (!page) return;
    if (on && !card) build();
    if (card) card.hidden = !on;
  };
  let asks = 0;
  const set = (on, play) => {
    const n = ++asks, land = () => n === asks && swap(on)(); // a click during the fire lands at once; the fire's own late swap must not undo it
    sw.dataset.dragon = on ? 'off' : 'on';
    return play ? deck.go(on ? 'guided' : 'dragon', land) : land();
  };
  sw.onclick = () => set(sw.getAttribute('aria-checked') === 'true', true);
  set(read());
})();
