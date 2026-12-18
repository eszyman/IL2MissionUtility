# UI review rules

You are reviewing the user interface of IL2MissionUtility, a Windows desktop app (Rust, egui) that builds missions for IL2-Series Korea. Read only: do not edit anything, and do not try to build or run the app.

The author makes multiplayer, co-op and single-player missions with it and is its main user. He asked three questions:

1. Which buttons or controls do not make sense?
2. What could be improved?
3. What more could the app do automatically?

## How to look

1. Study the screenshots first, before any code, as someone who has never seen the app. Note what confuses you. That first reaction is worth having.
2. Then read the code behind each page: `src/ui.rs`, the files in `src/ui/` and `src/shell.rs`. `docs/src-guide.md` is the module map; search it, don't read it whole. Cover every page in the rail, including states and dialogs the screenshots don't show.
3. `USER_MANUAL.md` says what each control is meant to do. If a control needs the manual to be understood, that is a finding.
4. `HANDOFF.md` is a very long log. Don't read it whole. Before you suggest removing or changing a control, search it for the control's label. If the author asked for it to work that way, say so and only suggest a change if it keeps what he wanted.
5. Walk through these jobs in the code and count the clicks, choices and page changes each one takes:
   - Build a new deathmatch mission: front line, airfields, fighters for both sides, one bomber strike with an objective, weather, briefing, save.
   - Load an existing mission, add a second strike, save.
   - Change what wins the mission.
   - Build a flight in Template and get it into the mission.
6. If you cannot read the files or see the screenshots, make the first line of your answer `REVIEW BLOCKED:` followed by the reason.

## Look for

**Controls that do not make sense**
- Labels that do not say what happens, two names for one thing, or one name for two things
- Controls that do nothing, do the same as another, or only work after a step the page does not mention
- Disabled controls that do not say why
- Destructive actions that look like safe ones, or cannot be undone
- Settings on a page where nobody would look for them

**Improvements**
- Pages that are hard to scan, or that hide the main action
- Missing feedback: something happened, or failed, and the page does not show it
- Steps that send the user back and forth between pages
- Values typed in that could be picked on the map or from a list
- Defaults that most users would have to change

**Automation**
- Anything the user enters that the app already knows or could work out from the map, the date, the aircraft or the objectives
- The same value entered in more than one place
- Checks the user does by eye that the app could do before writing the file
- Jobs repeated for each flight, airfield or side that could be done once
- Mistakes the app could offer to fix, not just report

## Fixed points

- DPRK / NATO wording, 12 px minimum text and 28 px minimum control height are rules.
- The same inputs must still write the same files, unless you mark a suggestion as an output change.
- Suggestions must be possible in egui.
- Skip code style and bugs that have nothing to do with the UI.

## How to report

Start with **Top five**: the changes you would make first and why, in one line each.

Then three sections, **Controls that do not make sense**, **Improvements** and **Automation**, best first, 10 items at most in each. For each item:

- **Where:** the page, the exact label, the file and line, and the screenshot if it shows there
- **Problem:** what the user sees, and where he gets stuck or loses time
- **Suggestion:** specific, including the new label or where the control should go
- **Saves:** the clicks or mistakes it removes, and how often that comes up
- **Effort:** small, medium or large, judged from the code

Then **Steps today**, a table of the four jobs: clicks and page changes now, and after your suggestions.

End with **Checked** and **Not checked**.
