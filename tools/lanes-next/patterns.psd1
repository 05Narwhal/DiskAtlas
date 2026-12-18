# What the supervisor recognises at the bottom of a pane (case-insensitive regexes, ANSI codes already stripped).
# Tune these when a state is missed or misread: unknown pane bottoms are logged as "UNREAD" in supervisor.log.
@{
    # A claude turn is running (the spinner line). Checked first: while it matches, only "stalled" is judged.
    Running     = 'esc to interrupt|ctrl\+c to interrupt'
    # The turn ended but a background shell or task of the session still runs (its footer says so): not idle.
    # Not "Ran 1 shell command": that is Claude's own tool summary and sits in the last lines after almost every turn. Found 2026-12-15: it made every
    # hand-off wait the 4 min grace for a "background task" that did not exist. The footer form ("1 shell", "2 background tasks") still matches.
    Background  = '(?<!Ran )\d+\s+(background\s+)?(tasks?|shells?|bash(es)?)\b(?!\s+commands?\b)|background task'
    # Claude Code's "do you trust this folder" dialog (a profile that has not seen the repo yet). "No, exit" is pre-selected, and the
    # screen has a "> " cursor line, so without its own kind it reads as an idle input box and a nudge would quit the session.
    # The supervisor answers it (Resolve-TrustDialog: Down, Enter). Checked over the last 25 lines: the dialog is tall.
    Trust       = 'Quick safety check: Is this a project you created or one you trust|Yes, I trust this folder'
    # A permission or confirmation prompt in a lane. Never answered by the supervisor: it goes to Julian.
    Permission  = 'Do you want to (proceed|make this edit|create|run|allow|overwrite|delete|fetch)|Allow (once|always)|\byes, and don.t ask again|\(y/n\)|Press Enter to continue|Would you like to'
    # Subscription or rate limits. ResetTime pulls "3pm", "5:30 pm", "17:00" out of the same text.
    UsageLimit  = 'you.ve hit your (usage )?limit|usage limit (reached|will reset)|limit reached\b.{0,40}resets?|5-hour limit reached|weekly limit reached'
    ResetTime   = 'reset[s]?\s*(at\s*)?(?<t>\d{1,2}(:\d\d)?\s*(am|pm)?)'
    # Transient API or network failures that a plain "continue" recovers from.
    ApiError    = 'API Error|overloaded|Request timed out|Connection error|fetch failed|ECONNRESET|socket hang up|Internal server error|Service Unavailable|stream (was )?(closed|ended) unexpectedly'
    # Astera transport: the manager shows a question (AskUserQuestion) that waits for Julian. The supervisor does not nudge it then.
    ManagerDialog = 'Enter to select|Esc to cancel|to navigate|Type something'
    # The context is full.
    Context     = 'Prompt is too long|context (window|limit) (is )?(full|exceeded)|conversation is too long|Context left until auto-compact: 0%'
    # The pane is back at the shell after a launch or a claude crash: these lines say it was a command failure.
    LaunchError = 'is not in lane|has no effort|Plan file not found|not recognized as|CommandNotFoundException|ParameterBinding|Cannot find path|Exception|error:|fatal:'
}
