//! A prompt check next to the prompt box: plain rules from the prompting course (DeepLearning.AI, May 2026,
//! https://youtu.be/8ib4Qnh2HFE) that can be tested on the prompt text alone. Each finding says what to change and
//! where in the course it is taught. Advice only: nothing is changed or blocked.

use serde::Serialize;

pub const SOURCE: &str = "https://youtu.be/8ib4Qnh2HFE";

#[derive(Serialize, Debug, PartialEq)]
pub struct Finding {
    pub id: &'static str,
    pub say: &'static str,
    /// seconds into the course video where it is taught
    pub at: u32,
}

fn any(t: &str, words: &[&str]) -> bool {
    words.iter().any(|w| t.contains(w))
}

pub fn check(text: &str) -> Vec<Finding> {
    let t = text.to_lowercase();
    let mut out = vec![];
    let mut add = |id, say, at| out.push(Finding { id, say, at });
    if t.contains("step by step") && any(&t, &["think", "reason"]) {
        add("step-by-step", "\"Think step by step\" is old advice. For a hard problem write \"think hard\"; the model then reasons at length.", 4189);
    }
    if any(&t, &["don't you think", "dont you think", "isn't it true", "wouldn't you agree", "do you agree that", "surely "]) {
        add("leading", "The question hints at the answer you hope for, so the agent tends to agree. Ask neutrally, for example for the pros and cons of each option.", 4686);
    }
    let review = any(&t, &["review", "critique", "feedback", "evaluate", "assess"]);
    if review && any(&t, &["i'm proud", "i am proud", "my great", "my brilliant", "i love this", "my best"]) {
        add("ownership", "Saying you are proud of the work pulls the review toward praise. Leave it out and let the work speak.", 4686);
    }
    if any(&t, &["only the positive", "only positive", "only the good", "only the negative", "only negative", "only the bad"]) {
        add("one-sided", "Asking only for the good or only for the bad makes the analysis one-sided. Ask for both.", 4686);
    }
    let options = ["3 ", "three", "five", "5 ", "options", "variants", "ten", "10 ", "twenty"];
    if any(&t, &["brainstorm", "ideas for", "come up with ideas", "name ideas"]) && !any(&t, &options) {
        add("options", "Ask for 3 to 5 distinct options, say what you like and dislike, then ask again.", 3022);
    }
    let builds = any(&t, &["build ", "make ", "create ", "write "]) && any(&t, &[" app", " game", "website", "web page", "web app", " tool", "dashboard"]);
    if builds && !(t.contains("input") && t.contains("output")) {
        add("app-blocks", "For an app, game or tool, name three things: the goal, what the user puts in (inputs) and what it shows or returns (outputs).", 7568);
    }
    let scores = any(&t, &["score it", "score this", "score the", "give it a score", "rate it", "rate this", "grade ", "out of 10", "out of 100"]);
    if scores && !(any(&t, &["yes/no", "yes or no", "true or false", "criteria", "rubric"]) && t.contains("sum")) {
        add("rubric", "For a fair score, give yes or no criteria, score each one, and sum the points at the end.", 5469);
    }
    if any(&t, &["write an article", "write a blog", "write an essay", "write a post", "write a report", "write a chapter"]) && !t.contains("outline") {
        add("outline", "For long writing, ask for a few outline options first, pick one, then draft from it.", 5011);
    }
    let files = any(&t, &["files", "folder", "directory", "repo"]) && any(&t, &["delete", "move ", "rename", "reorganize", "reorganise", "organize", "organise", "clean up"]);
    if files && !any(&t, &["propose", "plan first", "show me the plan", "before you", "wait for"]) {
        add("plan-first", "Before files are moved, renamed or deleted, have the agent propose the plan and wait for your yes.", 3770);
    }
    let recent = any(&t, &["latest", "this week", "today's", "news", "this year", "up to date", "up-to-date"]);
    if recent && !any(&t, &["search the web", "web search", "search online", "look it up", "look up", "browse"]) {
        add("web", "This depends on recent facts the model may not have. Tell it to search the web, and for health or science, official or peer-reviewed sources.", 1253);
    }
    let docs = any(&t, &["attached", "these files", "the documents", "the pdf", "spreadsheet", ".csv", "the contract"]);
    if docs && !any(&t, &["read all", "read every", "read the whole", "read it all"]) {
        add("read-all", "Tell the agent to read all of it and think hard before it answers.", 86);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(t: &str) -> Vec<&'static str> {
        check(t).into_iter().map(|f| f.id).collect()
    }

    #[test]
    fn each_rule_fires_on_its_case_and_stays_quiet_once_fixed() {
        assert_eq!(ids("Think step by step about the cache bug."), ["step-by-step"]);
        assert_eq!(ids("Think hard about the cache bug."), Vec::<&str>::new());
        assert_eq!(ids("Isn't it true that Rust is faster here?"), ["leading"]);
        assert_eq!(ids("Review my essay, I'm proud of it."), ["ownership"]);
        assert_eq!(ids("Brainstorm a name for the app idea."), ["options"]);
        assert_eq!(ids("Brainstorm five names."), Vec::<&str>::new());
        assert_eq!(ids("Build a game where the cat jumps."), ["app-blocks"]);
        assert!(ids("Build a game. Inputs: arrow keys. Outputs: score on screen.").is_empty());
        assert_eq!(ids("Grade this story out of 100."), ["rubric"]);
        assert!(ids("Grade this story: yes or no criteria, one point each, sum at the end.").is_empty());
        assert_eq!(ids("Clean up the files in my Downloads folder."), ["plan-first"]);
        assert!(ids("Clean up the files in my Downloads folder. Propose the plan first.").is_empty());
        assert_eq!(ids("What is the latest release?"), ["web"]);
        assert_eq!(ids("Compare the attached quotes."), ["read-all"]);
        assert_eq!(ids("Write a blog post about Rust."), ["outline"]);
    }
}
