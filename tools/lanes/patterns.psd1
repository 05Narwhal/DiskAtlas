# What the supervisor recognises at the bottom of a pane (case-insensitive regexes, ANSI codes already stripped).
# Tune these when a state is missed or misread: unknown pane bottoms are logged as "UNREAD" in supervisor.log.
@{
    # A claude turn is running (the spinner line). Checked first: while it matches, only "stalled" is judged.
    Running     = 'esc to interrupt|ctrl\+c to interrupt'
    # The turn ended but a background shell or task of the session still runs (its footer says so): not idle.
    Background  = '\d+\s+(background\s+)?(tasks?|shells?|bash(es)?)\b|background task'
    # A permission or confirmation prompt in a lane. Never answered by the supervisor: it goes to Julian.
    Permission  = 'Do you want to (proceed|make this edit|create|run|allow|overwrite|delete|fetch)|Allow (once|always)|\byes, and don.t ask again|\(y/n\)|Press Enter to continue|Would you like to'
    # Subscription or rate limits. ResetTime pulls "3pm", "5:30 pm", "17:00" out of the same text.
    UsageLimit  = 'usage limit|limit reached|limit will reset|you.ve hit your|resets? (at )?\d{1,2}(:\d\d)?\s*(am|pm)?'
    ResetTime   = 'reset[s]?\s*(at\s*)?(?<t>\d{1,2}(:\d\d)?\s*(am|pm)?)'
    # Transient API or network failures that a plain "continue" recovers from.
    ApiError    = 'API Error|overloaded|Request timed out|Connection error|fetch failed|ECONNRESET|socket hang up|Internal server error|Service Unavailable|stream (was )?(closed|ended) unexpectedly'
    # The context is full.
    Context     = 'Prompt is too long|context (window|limit) (is )?(full|exceeded)|conversation is too long|Context left until auto-compact: 0%'
    # The pane is back at the shell after a launch or a claude crash: these lines say it was a command failure.
    LaunchError = 'is not in lane|has no effort|Plan file not found|not recognized as|CommandNotFoundException|ParameterBinding|Cannot find path|Exception|error:|fatal:'
}
