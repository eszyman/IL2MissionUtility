# IL-2 Group Generator — User Manual

This utility builds IL-2 Sturmovik Great Battles `.Group` files for the Korea map. Each mode writes (or rewrites) a group you import into the mission editor. It does not run the mission; it prepares linked MCU logic so random fighters, exclusive bomber plans, random ground units, multiplayer airfields, and period front-line icons behave correctly in-game.

Use **Help** (or **F1**) on any page to open this manual at that topic. **Esc** closes it.

---

## Overview

### What this is for

You author small, well-named templates in the IL-2 editor, then use this app to clone, randomize, and link them. The output is a `.Group` plus language sidecar files (`.eng`, `.chs`, …). Drop the group into a mission, move the copies onto the map, and save.

### Modes

The rail on the left is a tree. Every page is one item, and it stays visible while you work:

- **Map** — **Airfields**
- **Forces** (overview: **Ground units**, **Aircraft**, Build forces) — **Template** (with **Army Generator** and **Air Support Library** under it, and **Activation** under the library), **Automatic Fighters**
- **Mission** (the summary) — **Objectives**, **Weather**, **Briefing**
- **Settings** — the four folders the utility reads and exports to, and the harvester options

The app opens on the page that was up when it was last closed (the first time, **Template**); Activation also comes back on its Timer, Scramble or Exclusive sub-mode. A page with sub-modes shows them in the header: Template **1 · Formation** / **2 · Order of battle**; Army Generator **New from templates** / **Rework existing**; Airfields **Airbases** / **Harvester**. On Map, the dock tab that was called Forces is now **Layers**.

- **Template Builder** — author one memory-efficient unit group (activate or spawn, checkzones, per-unit orders) that Exclusive Activation and Army Generator can load.
- **Army Generator** — many ground (or ship) copies; a waterfall picks an activate count, or **Spawn all** so every copy starts.
- **Automatic Fighters** — linked random CAP / intercept flights (N copies of one flight group, mutex through NodeGates).
- **Activation** — **Timer** (default): when the library's sorties may launch. **Exclusive**: several preplanned groups (bombers, recon, artillery) where only one plan can start at a time.
- **Airfields** — strip Freeflight / single-player logic from an airfield exported from `_gen.mission` so it works in multiplayer.
- **Map** — Korean War 1950–1953 map icons. Draw a box on the peninsula to clip the front, areas of influence, airfields, and towns.
- **Mission** — write a `.mission` for the current base map: title, time, clouds, precipitation, sea state, and a briefing, as single-player, co-op, or deathmatch.

### Typical workflow

1. Pick a mode.
2. Load templates or set options (Map needs no extra template beyond `References/`).
3. Click the page's export button (**Export Group**, **Export Fighter Pack**, **Export Sorties**, **Export Exclusive Pack**, **Export Clean Airfield**, **Export Base Map**) or **Save Mission As…** (or **Ctrl G**; **Ctrl O** is the tab's Load… / Open…, **Ctrl 1-4** opens Map, Forces, Mission or Settings, **F1** opens the help for the page you are on) and choose a save path.
4. In the IL-2 mission editor, import the `.Group`. Keep the sidecar files next to it.
5. Move groups from the parking grid onto the map. Do not break the MCU names this app relies on.

Generated copies park in a square **10 km** grid starting at map **40000, 40000** (except Airfield, which keeps the airfield where it was, and Map, which projects onto Korea).

### Country and coalitions

IL-2 checkzones use coalition lists, not country IDs.

- **NATO** (USA) planes: coalition **`[2]`**, shown as **NATO [2]**
- **DPRK** (USSR, DPRK, PRC) planes: coalition **`[1]`**, shown as **DPRK [1]**

Country **500-series** (501 USSR, 502 DPRK, 503 PRC) sets Automatic Fighters' Zone In / Zone Out to DPRK `[1]`. Country **600-series** (601 USA) sets them to NATO `[2]`.

---



## Forces

**Forces** is the overview of what goes into the base map. **Ground units** (left) lists the army groups on the map, with **Load units…** (Ctrl O), which opens in the Army Generator folder (it never lists that folder by itself). Click a ground unit's or an air support mission's name to rename it; the generated group takes the new name ("Eastern First Armored") and a checked objective follows it. **Aircraft** (next to it) has the **Automatic fighters** cards and the **Air support** missions set up in the Air Support Library; each card has **Remove**, and a mission's **Open in library** takes you to it. **Build forces** opens Template, Army Generator, Air Support Library, Automatic Fighters and Exclusive Activation. **Export Base Map** (Ctrl G) writes everything listed.

Each ground unit card has a row with **Recce**, **Choke point** and **Reposition**.

- **Recce** marks the group for armed reconnaissance. The group's own side sees a dark blue box around it on the map from the moment the group starts. The other side sees nothing until one of its planes flies within 1 km of the group; a red box then appears for that side only, with a subtitle ("Recon: … spotted"). The boxes are drawn around a point near the units, not on them, so they show the area to search. When 60% of the group's units are killed, the boxes go after a minute, and after two minutes a black X (always drawn upright) is drawn for both sides and the whole group is deactivated: the units that are left, and the logic that would bring them back when players return. In a group made by the Army Generator, only the copies that win the draw show a box. A group that already has the old **Recc** subgroup comes in with Recce ticked, and Generate replaces that subgroup with the new one. Untick it to write the group with no recce logic at all. The map tag and subtitles name the group by a short description of what most of its units are — **Armor**, **Artillery**, **Anti-air**, **Supply**, **Infantry**, **Train**, **Ships** or **Radar** (a tie goes to the earlier in that list), or **Traffic Jam** for a choke point — not by the card name.
- **Choke point** parks the group as a traffic jam in front of a road bridge on its own side of the front, inside the area, about 10 km behind the line where it can: the road vehicles queue nose to tail on the road toward the bridge, bomb craters lie on and beside the road between the head of the queue and the bridge, and guns, infantry and supply boxes stand to either side. A group with "choke" in its name and craters in it comes in with Choke point ticked. Drag it on the map and it drops onto the nearest bridge approach. A road convoy (a truck column with two waypoints) whose route runs into a choke point stops about 60 m short of it; its later waypoint stops there too.
- **Reposition** parks the group again: at another bridge with Choke point on, otherwise along the front for its unit type.

## Air Support Library

Under **Template**. The left lists the strike packages in the **Air Support Library folder** (Settings) under **From the folder**, **Open package…** (Ctrl O), and the **Missions** they became. **Update** beside a file flies the selected mission (or the one open for editing) with that package instead: new aircraft, loadout and orders, while its target or CAP point, home, height, time slots, launches, preference and objective tie stay (a strike that swaps light aircraft for B-29s, or back, takes the new package's height). A package of the other side is refused. Handy for patching missions. Choose several files in Open package… and they open one after another (**Package 2 of 4**, **Next package** skips one). The built-in packages (F-80C, F-51D, Yak-9P, Il-10, B-29) are no longer listed; build a package in Template and save it to the library folder instead. The middle sets up the package open there (**Fighter Sweep** or **Strike**, target, home base). A package that already flies a strike opens on **Strike**, a CAP on **Fighter Sweep**; a fighter strike package can still be switched to Fighter Sweep, and a package with B-29s flies the strike only. With no mission area drawn the page says so and offers **Set mission area ›** before any target can be picked. **Picking the target (or CAP point) on the map places the sortie at once**, lists it on Forces › Aircraft and opens **Activation › Timer** with it selected; there is no separate button to press. **Make the target a NATO objective** (or DPRK), above the target, also lists the map objects within 500 m of the target on that side's Objectives, with the count needed shown in the status line. Untick it for a diversion. It remembers the last choice. **Add to mission and set timing** (on the Mission row) is still there for a target chosen from Imported units below, and **Close draft** closes a package that is not placed. For a mission opened from Missions the buttons are **Apply changes** and **Remove from mission** (Ctrl Z brings it back). A CAP point can be picked anywhere on the map, over friendly or enemy ground. A picked target or CAP point is listed under the pick button (× takes it off) with a small map of the area, front, home base and target. Fighter Sweep works with any fighter package from the folder: a strike file flies the CAP with its own aircraft (lead's type, country and skill, up to 8 planes); the file is not changed. **Home base**: **Rear of the area** is the south-east corner of the area for NATO and the north-west corner for DPRK; **Pick on the map** sets any point as the home instead. **Altitude** is on both Fighter Sweep and Strike (also on the sortie in Activation › Timer). A CAP's aircraft and patrol points all fly that height. A strike opens on the package's own height (B-29s 8000 m, others as built) and moves up or down as a whole: escorts and bomber boxes keep their spacing, every waypoint and the home proximity follow, aircraft never go above their ceiling (nor below 300 m), and aircraft that start on the ground stay there. The AI still picks its own height for the attack run. Clicking a mission under Missions opens it here again so its sweep or strike, target and home base can be changed; a new pick on the map is its new target and is applied at once. Changing the package keeps its launch settings (start, runs, preference, distribution, included or left out, its place in the order) and whether it counts on Objectives. A retargeted strike that counted as an objective takes its old target off and puts the new one on. **Export Sorties** writes the sortie group into the library folder by default. Template's **Send to › Air Support Library** opens a package here without a file.

**B-29 heavy raid** is the large NATO bomber package, modelled on the developers' Black Thursday mission: 64 B-29s in four boxes of 16, each box in Combat box formation with its own lead. The lead box flies at 7500 m, a box behind on its left at 8000 m, a box behind on its right at 7000 m, and a slot box trailing at 6500 m, so the boxes stay apart where their routes meet at the target. Every box flies the Template's heavy strike: an IP at least 10 km out, a bomb run over the target, home to WP 2 after its own bombs are away, and an abort when half the box is killed or damaged. The package ends when every box is home or shot down. It opens on **Strike**; there is no fighter sweep for bombers. 64 AI bombers are a heavy load for a server.

On the Map, each box after the first has an aim point, a small circle labelled with its lead and "aim" (for example **Blue 21 aim**). They start just around the target, so every box bombs it. Drag an aim point onto another target to send that box there: its bomb run and its Bombs Away check move with it, and the box flies home from that target. Shift-drag snaps it to a target, like the main one. Moving the main target takes the aim points that are still on it along. Zoom in to pick up an aim point that sits on the target. After its bombs are away a box ends the attack, re-forms, and heads home. Each box starts in the Combat Box placement, in the developers' Black Thursday slots and in their diamond of boxes, so it flies off already in formation. Like theirs, every box flies its own route parallel to the lead box's, with its IP moved by its place in the diamond. The shared IP is set far enough out that every box's IP is at least 10 km from the target. Each box is taken out of the mission as soon as it is home (or wiped out, or its long failsafe runs out): its lead's orders end and its aircraft are deactivated two seconds later, so a box never circles home waiting for the others. The mission ends when the last box is done. A box is home when its lead is within 10 km of WP 2: a 16-ship box turns too wide to pass within the usual 300 m, and a box that kept missing it circled until its failsafe ran out. Library packages fly the speed the Template Builder suggests for the aircraft (90% of cruise; 320 km/h for the B-29), so wingmen that fall behind can catch up.

## Activation

Under **Air Support Library**. Two sub-modes in the header; **Timer** comes up first, after that Activation reopens on the one shown last.

- **Timer** — the missions on the left, how sorties play out with the timeline and the selected mission's options (show on the map, **Target counts toward the NATO/DPRK objective**, include, start, runs, **Edit route and target** / **Duplicate and retarget…** / **Duplicate** / Remove) in the middle, and **When a sortie may launch** on the right. On the timeline the selected mission's bar is highlighted and its marks ringed; click anywhere on a row (each is 28 px high) to select that mission. A route that runs past the mission window ends in an amber cap with **+N min past**. **Launch distribution** sets where a sortie's marks sit in the window, and **Scheduled launches** how many times it fires. On **Scramble** the primary button is **Save Mission As…**, because scrambles are written with the mission.
  - **Timeline** (on a timer) — the mission is cut into **time slots** (*Time slot, minutes*, 10 by default: 18 slots in 3 hours). Each sortie has its own row with a block for every launch; a block launches at the start of its slot (the first slot a minute in). **Drag a block** to move that launch to another slot. A sortie never launches so late that more than about 15 % of its flight would still be under way when the match ends: the slots past that are shaded in its row and laying out (Even, Front, Middle, Rear) stops before them. You can still drag a block, bump a sortie or move a slot's column all the way to the end; the block's hover then says it is still flying when the match ends. For the selected sortie: **Scheduled launches** (how many blocks), **Drop on the timeline** — Even, Front, Middle or Rear lays them out again — and **Bump, first slot** slides them all along together. Several sorties can share a slot; by default they all launch, 30 s apart. **Launches per slot** (0 = all) sets how many of each side launch from a shared slot, and a slot can have its own number: click it in the strip above the rows (all → 1 → 2 …); drag that box left or right to move every launch in the slot, and its number, together. When a slot launches fewer than it holds, they are picked by **Preference**, and each block shows its chance ("20%"), its colour fading with it; the line under Preference lists its chances. **Active at Once** (NATO, DPRK) is each side's capacity, both on one scale; tick **Only one package at a time** to allow strictly one package of either side in the air (scrambles included) instead: a block outlined in amber misses its slot because that side is already full (no backlog). The faint gold bar behind a block is its route time. Airbase **scrambles** have a row per side: the shaded windows are when a scramble may go up — the slots with nothing planned, kept clear of the next launch by the scramble's own time, and never while a sortie is out. They fill themselves in as you place sorties.
  - **Overall launch chance, percent** — at each mark, the chance a sortie launches at all (one number; it replaces Skip a turn and Launch chance, which multiplied).
  - **Preference** (1–10) — 10 against 5 is picked twice as often. With a check zone every mark is one draw among all the missions; on a timer it decides between sorties sharing a slot that launches fewer than it holds. The line under it gives the real odds.
  - **Loading a mission written before this version** — each sortie starts at that file's First wait. A sortie read back out of a generated mission also drops the links it had into the old activation logic, the other sorties and the objective counters; Generate writes them again with the new numbers. Links from a logic block straight to a plane or vehicle (rather than its entity) are dropped too.
- **Exclusive** — the plans described under **Exclusive Activation** below. **Send to Forces** puts them into the base map, one active at a time; until then Export Base Map leaves them out and says so. The page says **Included in mission · N plans** or **Ready to send · N plans** above the list (**Mutually exclusive plans**: one runs, set off by its zones), and Forces › Build forces shows it too. A base map that already holds plans brings them back as sent.

## Settings

**Settings** holds the folders the utility uses, all defaulting to `C:\Program Files\IL2Series\game\data\Template` (Airfields to its `MP Airfields` folder):

- **Templates** — listed on Template (**Templates folder**, click to load); Template's Load… and Export Group open there.
- **Army Generator** — listed on Army Generator (**+ Add**, **Add all**); Add templates… and Export Group open there.
- **Air Support Library** — its strike packages are listed in the library; Open package… and Export Sorties open there.
- **Airfields** — the harvested airfield database, loaded on Airfields; the harvester files new airfields there and Export Clean Airfield opens there.

The **Harvester** part has the game Missions folder, **Radius** and **Keep AI planes**. The **Map** part has **Warden marks (Bullseye and Home Plate)**: untick it and the Map page neither shows nor exports the Warden marks (Export Base Map notes that they were left out). It also has **Random flight names and tail numbers** (on by default): each Export Base Map gives every AI flight its own colour and flight number, drawn fresh each time, so missions no longer all start with Red 11 and no two flights in one file share a name. There are 54 names: a mission with more flights than that shares them out evenly. The seat digit stays (a four-ship is still x1–x4, a 16-ship B-29 box x1 to (x+1)6), and the number painted on the aircraft changes with the name. Hand-named aircraft and player aircraft keep their names. Untick it to keep the names the templates gave. Either way, a flight in which two aircraft share a formation number (a B-29 box saved before this version can hold two "Red 19"s) is numbered in list order again. Changes are saved at once to `%APPDATA%\IL2MissionUtility\settings.ini` and come back next time.

### Map photos (high detail)

The detailed Korea map on the Map page is made of photographs of the IL-2 mission editor map. They are about 1.5 GB, so they are **not built into the utility and not in the GitHub download**. Without them the Map page uses a built-in picture and **stops zooming at 12×** (zooming further says so once). With them it opens on the editor map and zooms to **48×**, with the close-up photos from 8×.

**Settings › Map photos** shows a ✔ or ✖ for each of the two photo sets and where each was found. To get the high-detail map:

1. Get the **MapCapture** folder. It is `References\MapCapture` in the IL2MissionUtility source folder (captured from the mission editor with `tools\mapcapture`, see its README), or a copy from whoever gave you the utility.
2. Only these parts are used (about 1.5 GB); the rest of the folder (12 GB) can be left out:
   - `MapCapture\calibration.json` and `MapCapture\tiles\` (the close-up photos)
   - `MapCapture\lod0\calibration.json`, `lod0\korea_editor_map.json`, `lod0\korea_editor_map_extents.png` and `lod0\tiles\` (the zoomed-out photos)

   The `.tif` and big `.png` mosaics, `lod1`, `lod1_old`, `sample`, `clouds_origianl` and `debug` are not read. From the source folder this copies just the needed parts:

   ```
   set SRC=C:\IL2MissionUtility\References\MapCapture
   set DST=D:\Wherever\MapCapture
   robocopy "%SRC%" "%DST%" calibration.json
   robocopy "%SRC%\tiles" "%DST%\tiles" /E
   robocopy "%SRC%\lod0" "%DST%\lod0" calibration.json korea_editor_map.json korea_editor_map_extents.png
   robocopy "%SRC%\lod0\tiles" "%DST%\lod0\tiles" /E
   ```
3. Either click **Browse…** next to **Map photos** and pick that MapCapture folder (or the folder that holds it, or the one that holds `References\MapCapture`), or put it next to `IL2MissionUtility.exe` as `References\MapCapture` and leave Map photos empty.
4. The Map page picks the photos up at once. If a set was already loaded from another folder, the new folder is used the next time the utility starts.

Running the utility from the source folder (for example `cargo run`) finds `References\MapCapture` there by itself, which is why a debug build zooms further than a release exe copied somewhere else.

The **Version** part says which version this copy is and how it compares with the latest release on GitHub. The utility asks GitHub each time it starts; **Check again** asks now, and **Open the release on GitHub** goes to the release page. When GitHub has a newer release, the bottom of the rail shows **Newer release: v… ›** above **Version …**; either line opens Settings. To update, download the new exe from the release and replace the old one; your settings stay in `settings.ini`.

## Mission objectives

**Mission › Objectives** sets what each side must destroy to win. A side completes its objective when it reaches any one goal. The top of the page says it in numbers for each side (**NATO wins when any goal is met** · Destroy 56 of 170 DPRK units (33%) · OR destroy 4 of 12 map targets (33%) …), with the same rounding Generate uses; a side with no goal says so. **How the mission ends** follows right under it. How the mission ends depends on what is in the air:

- **A strike tied to that goal is in the air.** Everyone is told that the mission ends after the bombers (or the strike) have left. When it has gone home or been shot down, a **5 minute countdown** runs (each minute, then 30 s, 10 s and 5-4-3-2-1). If it has not left after 30 minutes the countdown starts anyway.
- **No such strike is in the air**, for example because players did it. Everyone gets a warning at **10 minutes**, then the same 5 minute countdown.
- **Enough mission aircraft are shot down and none is left.** The 5 minute countdown starts at once.
- **Both sides meet a goal.** The first one sets the clock and the second does not restart it. Both are recorded as met.
- **Every raid fails.** When every strike on a side's targets is over and the goal is not met, the other side wins and the 5 minute countdown starts. **Defender wins if every raid fails**, under How the mission ends, turns this off. With strikes that repeat, a raid is over only when the last repeat is. If enough is destroyed by the time the last strike is over, the raid has not failed. If the target falls later, during the countdown, both sides are recorded as winners.

No further missions launch once the ending has started, and that includes airbase scrambles that share Active at once. A strike is tied to a goal when its aircraft are what the goal counts, or when it belongs to the side that scores and attacks within 1 km of one of the goal's targets. The result of Generate lists which strikes each goal waits for. Players are never waited for.

The win is recorded at the end of the countdown, not when the goal is reached, because a dedicated server ends the mission by itself a few seconds after a win is recorded (`missionEndTimeout` in the `.sds` file).

Below that, **NATO objective** lists the DPRK forces NATO can destroy, and **DPRK objective** the NATO forces: **Placed units** (check the ones that count; **Select all** / **Clear selection** do a whole side at once), **Mission aircraft** (check the missions that count) and **Automatic fighters**. Each list has its slider right under it: **placed units to destroy** (percent of the checked units), **mission aircraft to destroy** (aircraft from the checked missions) and **automatic fighters to destroy**. 0 aircraft leaves that goal out. Placed units have their own counter (`Units 40% required`), so they are a separate goal from the map targets.

On the right, **Map targets to destroy** is each side's share of the targets picked with **Pick NATO targets** / **Pick DPRK targets** (a 500 m circle on the map; every reference block inside it is listed). A strike's target can be put there from the Air Support Library or the Timer instead (**Make the target a NATO objective** / **Target counts toward the NATO objective**). The map's **Unit aiming markers** (tools 5 and 6) are something else: preview markers that aim placed units, not win conditions. Picked targets are drawn on the Map as a gold dot in a ring of the side whose objective it is, also while you pick more. They are written into the base map and the mission, and come back, with the sliders and the checked units and missions, when that base map or mission is loaded.

## Mission

### What it writes

**Save Mission As…** is on this tab and on Map. It writes a `.mission` file and an `.eng` description. The file holds the base map from Map (the area, the front, and the units) plus the weather, time, and briefing, as the mission type picked on the summary. **Export Base Map** still writes only the `.Group`.

**Load mission…** (Ctrl O) reads a `.mission` this utility wrote, and the `.eng` beside it. It fills in the title, time, weather, and briefing, and switches to the file's mission type. The group stored in the mission is loaded onto the Map tab, the same way Load base map reads a `.Group`. The Map strip moves to the last dated mark on or before the mission's date, and the Mission date keeps the file's day. A front stored in the mission stays as it was drawn. A mission written another way is refused.

### Summary, Weather, Briefing

**Mission** is the summary. On the left: the mission type, the **Date**, **Precipitation** and **Haze**, and **Sea state**. In the middle: the mission **Title** (edit it here), the cloud type, landscape, season, date and time, and the briefing as the file will hold it. **Weather** has **Time**, **Clouds** and **Season air** on the left and the cloud picture with the altitude scale in the middle. **Briefing** is only your text and its styles. Map's header names the mission once it has a title: **MAP - Dawn strike**.

### Mission type

**Single-player**, **Co-op**, and **Deathmatch** are a switch. Changing the type keeps everything else: title, date and season, time, clouds, wind, precipitation, sea state, and briefing. To make the same mission in two types, create it, switch, and create it again under another name. The file stores single as 0, co-op as 1, and deathmatch as 2.

### Weather

The middle of **Weather** shows the landscape, season and date of the mission, and the cloud type from the editor's list. Scroll that list to change type. The picture follows the mission hour. From 8pm through 6am it is one night frame. From 7am through 7pm each hour has its own picture of that cloud type. Minutes stay on the hour. Under it, a scale marks sea level, the highest measured ground in Korea (2,509 m), and the cloud base. Drag that line, or use Cloud base, to move the deck.

Wind direction, wind speed, temperature, and pressure start at values typical of the mission season. Winter is 8 m/s from 330 deg, early spring 6 m/s from 320, late spring 4 m/s from 250, summer 5 m/s from 200, and fall 6 m/s from 340. Move any of those sliders to keep your own numbers. **Season typical** puts the season values back. On the summary, precipitation is rain or snow. None writes `PrecType = 0`. Rain writes `PrecType = 1`. Snow writes `PrecType = 0` with a level above 0. **Haze** runs from 0.00 to 1.00, under Precipitation. 1.00 is the thickest. Sea state runs from calm to high.

### Briefing

**Briefing** holds the text you edit. The summary shows it as written.

**Date** is on the summary's left, written as 25 June 1950 with its season. It follows the Map strip date, and moving the strip on the Map tab replaces any date set here. Change the day, month, or year to set the date in the briefing and in the mission file. The date also sets the season: the landscape the file loads (`wi`, `sp`, `su`, `au`) and the typical wind, temperature, and pressure. Winter runs from 20 November through February, early spring is March, late spring runs to 20 June, summer through August, and fall to 19 November. Changing the date here never moves the front. **Map date** follows the strip again.

Select words and use **Bold**, **Italic**, **Underline**, or **Mono**. The entry shows the formatting as you apply it. The game shows a color tag, a bullet list, or a numbered list as plain text, so the briefing does not set those.

Pasted text keeps its formatting. Copy from Word, a web page, or a mail, and bold, italic, and underline come along; so do the styles of text copied in the briefing itself. Text with HTML tags in it is turned into styles too: `<b>bold words</b>`, `<i>…</i>`, `<u>…</u>`, and `<br>` for a new line. `<ul>underlined words</ul>` is read as underline, unless it holds `<li>` items. A `<` that is not one of these tags stays as you typed it. Tags typed by hand stay text. Colors, fonts, sizes, and links are left out.

The description stores that as the game's HTML (`b`, `i`, `u`, and mono). The summary shows the date and weather, the balloon report, your text, and the airfield radio chart. The chart lists NDB data for airfields in the area. It is not part of the text you edit, and Load leaves it out. Ident codes are Latin letters.

**Date:**, **Weather:**, **Temperature:**, **Weather balloon report:**, and **Airfield NDB List:** are underlined. The weather line names the sky as Clear, Partly Cloudy, Mostly Cloudy, or Overcast (heavy and overcast both read as Overcast), then the cloud base, precipitation, and sea state (slight sea state). Wind reads "Wind at ground level, from 250 deg, 4m/s". Temperature and pressure follow. The balloon report then lists the wind at the ground, 500 m, 1000 m, 2000 m, and 5000 m, and the turbulence (none is "No turbulence"). Height and speed stay in the game's unit tags so the briefing can show meters or feet.

---

## Keyboard shortcuts

Every shortcut also shows in its button's hover text.

### On every tab

- **Ctrl G** — the tab's primary button: **Export Group** on Template and Army Generator, **Export Fighter Pack**, **Export Sorties** (Air Support Library and Activation › Timer), **Save Mission As…** on Activation › Scramble and Mission, **Export Exclusive Pack**, **Export Clean Airfield**, **Export Base Map** on Map and Forces, and a manual save on Settings. Nothing happens while that button is disabled.
- **Ctrl O** — the tab's first header button, **Load…** or **Add…** (Automatic Fighters has none). Load asks first when it would replace unsaved edits.
- **Ctrl Z** — undo the last **Remove**, **Clear** or **Reset** on this tab (Template, Army Generator, Exclusive Activation, Map). The status bar names what it will undo, with an **Undo** link that does the same.
- **Ctrl 1–4** — open a top rail item: Map, Forces, Mission, Settings.
- **F1** — open Help at this tab's topic.
- **Esc** — close a dialog (same as **Cancel**), or this Help window.
- **Enter** — confirm a dialog, unless **Cancel** has the keyboard focus.

### On the Map tab

- **1–6** (when you are not typing) — pick a tool: **1** Select AO / move units, **2** Draw front, **3** Salient, **4** Attack arrow, **5** DPRK objective, **6** NATO objective. Picking another tool drops a half-drawn line, like Esc.
- **Esc** — drop a line being drawn (a salient, an arrow, or a front drag still under way) and return to Select. A finished front stays.
- **Shift** + click — keep an objective tool for more clicks instead of returning to Select.
- **Ctrl Z** / **Ctrl Y** — undo / redo. On Map, Forces, Air Support Library and Automatic Fighters these walk one history, in the order things were done: moving a unit, waypoint, flight, objective or air start (a whole drag is one step), each front click or drag, salient, arrow or eraser stroke, a **Clear** / **Remove**, and changes made from the side panels. Redo walks forward again.
- **← →** — step the front date one mark; **Home** / **End** jump to the first / last date.

Template, Army Generator and Exclusive Activation keep one step per tab. Editing the tab after a Remove, Clear or Reset drops that step, so Ctrl Z never throws away later work. The map history keeps the last 50 steps.

---

## Template Builder

### Intended use

Author **one** unit group that is cheap for a multiplayer server: units stay disabled until a player enters **Zone In** (visual range / line of sight from the group center), then clean up when everyone leaves **Zone Out**. Choose **Activate Units** or **Spawn Units** depending on the profile. The same file is a valid template for **Exclusive Activation** and **Army Generator** (`Zone IN`, `ENABLE / PULSE IN`, `MISSION END`). This mode never writes NodeGates.

Build a proximity-triggered unit group here, then use it with the **Army Generator** (or **Exclusive Activation**). The right panel names the selection first and the settings below it; when nothing is selected it previews the model picked in the list.

Template has two sub-modes, in the header:

- **1 · Formation** — pick the kind and model on the left, set how many (**×** beside **Add to Template**), and place the formation in the middle. With two or more aircraft, **Add as flight** adds them as one linked flight (1 lead + the rest as its wingmen) and leaves the lead selected for its orders; **Add to Template** still adds independent aircraft. The right panel holds placement, Activate or Spawn, waypoints and the catalog. The selected unit's options sit on the formation view.
- **2 · Order of battle** — the order tree fills the page. Select a unit, order or event to edit it in the right panel.

**Send to ▾** (header) hands the template on without saving a file. Type a **Name** (empty uses the loaded file's name, or the first unit), then pick:

- **→ Army Generator** — a template card on **New from templates**. Sending the same name again updates that card and keeps its influence and type.
- **→ Air Support Library** — opens a strike package on **Air Support Library** to set its mission (it needs a Strike order on the lead). Once its target is picked, it is listed on Activation › Timer.
- **→ Forces › Units** — places the group along the front with the other units on **Forces**. The same name replaces the earlier group.

Sent templates are kept for this session in a temporary folder; **Export Group** still writes a `.Group` where you choose.

Built-in models come from `ModelTypes.Group` (planes, vehicles, trains, ships) plus `Unit_Template_Fixed.Group` (**Fixed Units**). **User Added** starts empty. **Add group…** appends another `.Group` to **User Added** without replacing the built-in list. **Load catalog…** replaces the list.

### Catalog group (your model list)

Export one `.Group` from the editor with **subgroups named**:

- `Planes` or `All Planes`
- `Vehicles` or `All Vehicles`
- `Infantry` or `All Infantry` (squads are `Vehicle` objects in the editor; the catalog still lists them as Infantry)
- `Trains` or `All Trains`
- `Ships` or `All Ships`
- `Fixed`, `Fixed Units`, or `Fixed Objects` (AAA / static `Vehicle` scripts under `fixedobjects`)
- `User Added`

Trains are `Train` objects. The catalog lists every rail car on those prototypes; in **Unit details** use **Carriages** to add, remove, and reorder the cars that will be written (tender is selected by default). Inside each subgroup, place one prototype of each model: the world object (`Plane` / `Vehicle` / `Train` / `Ship`) **and** its `MCU_TR_Entity`, linked with `LinkTrId` / `MisObjID`. Names and Script/Model paths are read from those prototypes. Extra MCUs in the catalog are ignored. Loose units at the root are used only if those named subgroups are missing.

### What you set

- **Load…** — open a `.Group` to edit it in this mode. Files this builder already wrote (`Logic` with `ENABLE / PULSE IN`, `Zone IN`, `MISSION END`, and a `Units` subgroup) load seats, orders, zones, and bring-up as they are. Any other layout is **rebuilt** from the units and command MCUs (AttackArea, Formation, waypoints, …); proximity logic and formation spacing are laid out again on **Export Group**. The status line lists everything that was dropped or corrected (icons, extra checkzones, NodeGates, unmapped OnEvents, positions that were not a Template Builder formation, renamed Zone In, …). **Reset** asks first, then clears the builder so you can author a new template from scratch (the catalog is kept). **Ctrl Z**, or **Undo** in the status bar, brings the units back.
- **Bring-up** — **Activate Units** (parked entities) or **Spawn Units** (counter of 1 into a spawner whose **Objects** are the unit entities). Spawn is for independent units (targets, ambiance, or the same unit more than once). **Allow multiple spawns**: **Zone Out** always runs **MISSION END** cleanup and **Reset Counter** (zeros **DeathCount**). If the player ducks in, sees nobody, and leaves, that leave is the cleanup. **COOLDOWN** (minutes, default 5) starts only when **every** unit is destroyed (`OnKilled`, including aircraft — Korea does not raise `OnPlaneDestroyed`), even if the player is still inside — then it pulses **Trigger Spawner** for the next wave. A unit that hides is not deleted mid-fight; cleanup and counter reset wait for Zone Out. Unchecked is one-shot and COOLDOWN is 0 s. Only when a unit is a **Lead** with **followers** (target-linked wingmen) must that group be activated rather than spawned.
- **Add unit** — pick **Kind** (Planes, Vehicles, Infantry, Trains, Ships, Fixed Units, User Added; two rows of buttons), then narrow the list with the **Type** combo (fighter, bomber, light flak, …) and the **Country** combo (DPRK, PRC, USA, … — from the prototype’s `Country`). Each combo appears when that kind has more than one type or country, and the model list always shows only the models that match both. Then click **+ Add** on a model row (or double-click the row). Infantry pictures all use `assets/models/infantry.png`. The builder starts empty: the empty formation view offers **+ Add {model}** for the model picked in the list (or **Show model list** when the kind has no models). Picture, type, cruise speed, start status (altitude, engine running, warm start, or cold start), **payload**, and **modifications** show in the formation view. Click a seat on the diagram to see that unit instead. **Add unit** appends a row to the order tree: **UNIT**, then its chain. Select the unit, then use **+ Order ▾** (Command, Special and Report groups) or **+ Event ▾** above the tree. Click the unit chip to change the model to any other unit of the same kind (all Planes, all Vehicles, all Infantry, …). Each unit card shows the side marker, `{n} · {model}`, a role tag (**Lead ×4** for a lead and its flight size, **Follows 1** for a wingman) and a line `{country} · {skill} · {k} orders` (a wingman shows **lead's orders**: its own orders are not written). Drag a card to reorder; **×** removes the unit, and **Ctrl Z** or the status bar's **Undo** brings it back. Each unit has a **Role**: Independent (own orders, can spawn), Lead, or Follows a lead. If a Lead is already set, each newly added unit follows it and `NumberInFormation` (`#`) is numbered 0, 1, 2, … Wingmen are always numbered in list order: setting Follows, duplicating or removing a unit renumbers the flight, and Generate does it once more, so each aircraft gets its own name, tail code and slot (a 16-ship B-29 box is Red 11 to Red 26). Loading a group in which two aircraft of one flight share a number renumbers it the same way and says so. **Up / Down** on the selected unit (or in Unit details) move that seat up or down in the list; Follows / Cover / Attack / Also-apply indexes stay pointed at the same units. **Copy attributes to all** (select the unit to copy from first; with nothing selected the button is off and says so) copies country, skill, fuel, and flags from the selected unit onto every other unit, plus altitude between planes (never above each plane’s own ceiling); **payload and modifications copy only to the same aircraft type** (role, orders, and events stay). **Ctrl Z** undoes the copy. Adding another of the same type inherits that type’s payload and mods. Click a seat to highlight it. × on an order or event chip removes it; so do **Remove order** / **Remove event** under the selection. Either way the unit is selected afterwards, and **Ctrl Z** or the status bar's **Undo** brings the order back. Order delay is baked into the chain (one order at a time, with a timer between). Reports wait on spawn / attack / takeoff / land instead of the previous timer.
- **Per seat** — the selection panel lists one field per row (labels on the left). Country (alliance), skill (`AILevel` 0–4: Plain, Low, Normal, Veteran, Ace), fuel, **payload** (one loadout from `assets/Payloads.txt`, with an ordinance description), **modifications** (checkboxes or exclusive slots; written as IL-2 `ModMask` binary `1` / `11` / `10101` …). An aircraft can have both (F-51D bombs/rockets plus gunsight / radar / mirror / fuel / aerobatic). Vulnerable / Engageable / Limit ammo. Aircraft without a table yet keep a numeric payload id; adding rows to the text file and rebuilding picks them up. Transports such as C-47B / Li-2T use modification slots for cargo / ambulance. **AI RTB** and **Altitude** are planes only. AI RTB lets the aircraft leave its orders when it is hit or out of fuel or ammo and land at the nearest runway of either side, so it is **off unless you tick it**. That includes the player aircraft lists of airfields and air starts (**AI return to base**). A tick is kept in the template, in the mission and when you load either again, and Generate says how many aircraft have it on. Files from before 2026-12-17, and groups made in the game's editor, load with it off; tick it again if you want it; the slider runs from 0 m to that aircraft’s reported ceiling. **Start** is **Airstart**, **Running** (runway, engines on), **Warm** (parked, warm engine), or **Cold** (parked, engines off). **Airstart** (`StartType` 0) puts every aircraft at 1500 m; the altitude slider can change that plane. Running, Warm, and Cold sit at 0 m. A prototype parked at 0 m comes in at 1500 m airstart; a prototype that already has a height keeps it. Further planes copy the last plane's height and start. Loading a group keeps its saved altitudes. Ground units and ships sit at 0 m and do not write plane-only keys (`AiRTBDecision`, `StartType`). **Trains** have a **Carriages** list: add, remove, and reorder cars from the catalog (the locomotive itself is the selected Train model; a matching tender is the default). Planes get flight numbers and tail codes; MiG-15bis on 501 keeps callsign 12 (Honcho).
- **Place** — formation (Inverted Vee is finger-four, also Vee, Combat Box, Pairs, Echelon, Line abreast, Column) and **how many per group**. Combat Box is the developers' B-29 box from their Black Thursday mission: one formation of up to 16 that all follow the leader, placed as four diamonds of 4 (the lead diamond, one behind on the right 100 m lower, one behind on the left 100 m higher, and a slot diamond trailing 200 m lower). It defaults to 16 per group and goes up to 16. More than one group of 16 makes more boxes, placed like the developers' four boxes: one big diamond of boxes (the lead box in front, one box 1.8 km back on the left, one 1.9 km back on the right, and a slot box 5.3 km back). Set each box's height on its lead; Black Thursday stacks them 500 m apart. Keep it at 16 for a full box: 4 per group would make four separate flights, each with its own lead and orders. The others default to 4 and go up to 8. Loading a group picks the layout its units sit in. A strike flight spawns turned toward its IP, and each box of a raid sits in its own place, so each flight is matched around its own lead and heading. **Drag a unit** in the formation view to place it by hand, for example to give fixed guns or vehicles some variety. It keeps that point instead of its Layout place, has a dashed ring, and the view header counts the moved units. The Place section shows **Moved · n by hand** with **Reset to layout**, the formation view shows **Reset formation (n)** at its top right while any unit is moved, and a selected moved unit has **Place · Back to layout**. Picking another **Layout** also puts every moved unit into the new layout. Undo puts back a single move or any of these resets. A layout only counts as a match when every unit is within 5 m of its slot. When nothing fits, the status bar says **Non-standard placement**, and every unit keeps its position from the file as a moved unit, measured from the template origin (Zone IN). A strike flight's wingmen are kept relative to their lead, because the flight still turns toward its IP. The Layout is then used only for units you add or reset; **Reset formation** lays the whole group out in the Layout shown, and picking a Layout lays it out in that one. Ground units and ships usually use Column. Spacing is always 150 m. The per-group count sits on the **Layout** row. If a unit is a **Lead**, **In formation** sets `NumberInFormation` for that flight (0 = lead) as a modifier on the per-group count. The diagram is the same style as before, now with map-like zoom (**−** / **+**, scroll wheel, **Fit**) and right-drag pan. **Zone In / Zone Out** rings are drawn to scale (zoom out to see them); the sliders show kilometres (the file stores metres). A gold **visual** ring marks the recommended combat radius for the current mix; when Zone In sits on that radius the label reads **IN · visual**. Waypoint diamonds sit north of the origin; with a **Goto WP** order selected, click a diamond to pick that WP.
- **Zone In** — visual range from the middle of the formation (line of sight). Defaults follow the seat mix and are not overwritten when you edit a slider, only when the mix kind changes: **aircraft** 16 km in / 35 km out (visual flag at 16 km), **ground** (vehicles, ships, fixed) 10 km in / 19 km out (visual flag at 10 km), **trains** (train-only or at least half trains) 19 km in / 30 km out (visual flag at 19 km). The empty builder starts on the aircraft pair. **visual range** appears beside a slider when its value is near that mix’s visual radius (about ±800 m), including Zone Out if you drag it there. **Zone Out** is always larger. **Trigger coalition** is who the checkzones watch: DPRK `[1]`, NATO `[2]`, or both. Zone In pulses a timer, then Activate/Spawn — not the MCU directly. **Disable Zone Out** leaves the group up when everyone leaves: Zone Out turns itself off and does not run **MISSION END**. Strike turns this on. Leave it off when a departure should still end the mission.
- **Missions** — **+ Mission ▾** sits left of **+ Order** and replaces the selected aircraft lead's orders. **CAP** starts with a **V-Form** formation (the finger-four / inverted V, flown loose), then flies a diamond (WP 1 → WP 2 → WP 3 → WP 4 → back to WP 1) at low priority and keeps circling until bingo guns, critical damage, or a wounded pilot, then a high-priority return-to-base waypoint (WP 5). Placed on the map, a CAP also heads home when its shift ends: the patrol stops, the current leg is dropped, and WP 5 is ordered half a second later; an abort goes home the same way. Reaching WP 5 ends the sortie there (the flight is removed two seconds later and its launch credit comes back), so a CAP no longer circles home until its fuel runs out. When you add, remove or reorder a lead's orders, the wingmen's events move with them. Bingo fuel is not an abort: jets raise it a few seconds after they start. **Strike** arms the flight with its first bomb loadout (or rockets, if it has no bombs), starts it in the air, and picks one of two methods from the aircraft. **Light** is for every aircraft but the B-29 and works like the saved F-51D, Yak-9P and IL-10 packages: **Pairs** (Heavy - Wedge for other bombers) at **1500 m**, a medium **Goto** to an initial point 8 km from the target, then a **Goto** on the target itself. Coming within 5 km of it starts a **3 km** AttackArea on ground targets and **Time on Target** together. The flight leaves when every aircraft is out of bombs or lost, or after 10 minutes; with no bombs or rockets it leaves when out of gun ammunition, or after 8 minutes. It then breaks off (**Force Complete**), waits 6 seconds, re-forms, and flies a high-priority **Goto** back to where it started, where **Mission Complete** ends it. It aborts when half the flight is killed. Two failsafes cover a missed waypoint: the flight turns for home if the attack has not started after twice the time the way out should take, and the mission ends after three times the leg home. Breaking off to fight enemy aircraft is off; add **Engage enemy aircraft** from **+ Event ▾**. **Heavy** is for a B-29 lead: **Combat box** at 8000 m, an initial point at least 10 km out, a bomb run over the target, home after Bombs Away, and an abort when half the flight is killed or damaged. On the Map, the attack changes to Attack Ground for a bridge, a dam, or an airbase the flight can bomb. DPRK aircraft start due north of the target; NATO aircraft start to the south-east. Each aircraft gets **OnKilled** with Then **All destroyed**: one **ALL DESTROYED** counter pulses **MISSION END** once every attacker is gone. **+ Mission › Strike** replaces the lead's orders; a template or package made earlier keeps its own until you apply it again. A waypoint-started **Time on Target** has the same failsafes as an option (**go home if a waypoint is missed**). Strike also turns on **Disable Zone Out**. Ground packages are not in this menu yet.
- **Orders** — **+ Order ▾ › Command** adds Attack, AttackArea, Behavior, Cover, Effect, Flare, Force Complete, Formation, **Goto WP**, Land, and **Take Off**. **+ Order ▾ › Special** adds **Time on Target** and **Mission Complete**. Ground units omit Cover, Land, and Take Off. **Attack** writes `MCU_CMD_AttackTarget`. **AttackArea** uses that unit’s known system range, **capped at 3000 m** (a 1 km MG gets 1000 m, not a 3 km bubble). If you enlarge the area past the weapon’s range, a warning is shown; **Match range** snaps it back. **Goto WP** is how waypoints are created: each hop is an order. Assign **WP 1**, then **New** to add the next. On arrival that WP pulses the next order’s timer (AttackArea, Time on Target, or the next Goto WP), not the MCU itself — so those timers are actually fed. The next waypoint is reached through that timer, not a WP n → WP n+1 MCU link. **Time on Target** is a timer pulsed from the same waypoint as Attack / AttackArea (not the previous delay, and a report stacked between them does not disconnect it). When it expires, the next order fires, including a home Goto that abort events also Then. OnAreaAttacked does not always fire; this timer is the failsafe that still sends the flight on. In the unit list, TOT stacks under the waypoint or attack it shares; reports that wait on a command stack on top of that hop like events. **OnSpawned** sits to the left of the first command, with a line, because it really does fire first. A line behind the chips shows the chain: **UNIT → OnSpawned → orders**. Select a unit, then **+ Order** or **+ Event** above the tree; **‹ ›** beside the selected chip move it. When an event **Then**s an order, that line is broken — cleanup waits for the event instead of the previous timer. Select an order to move it with the arrows on either side. **Mission Complete** pulses **MISSION END** (Force Complete, then deactivate / delete). The previous hop starts it only when no event Then’s that chip; otherwise one of those events fires cleanup. Put Land before Mission Complete if the flight should land first. Formation types are the Korea editor list (V-Form, Column - Pairs, Column - Flights wedge, Heavy - Wedge, and the rest of that dropdown for aircraft; On Road Column one-way, On Road Column two-way, Panic Stop, Continue Moving for vehicles). Aircraft formation density is loose for fighters, safe for attack aircraft and B-29s (as the developers' Black Thursday raid writes), and dense for other bombers. **Cover** targets another unit. When this seat is a flight lead with wingmen, `CoverGroup` is set and the order is lead-to-lead. Independent units cover the chosen unit directly. A unit cannot cover itself. Command orders have **Also apply to**: extra units share that one MCU (`Objects`). Default is this unit only — e.g. one AttackArea on six guns, another AttackArea on two others.
- **Reports** (**+ Order ▾ › Report**, teal chips) sit on top of the command they wait on, same as events — except **OnSpawned**, which is its own column to the left of the first command. **OnSpawned** is always first in the chain: `OnReport` Type 0, CmdId = the spawner, TarId = a timer, then the next order. **OnTargetAttacked** / **OnAreaAttacked** wait on Attack / AttackArea (CmdId = that MCU). Aircraft also have **OnTookOff** and **OnLanded** after Take Off / Land. The report’s **Then** list is the next command. Commands without a report between them still chain on timers. Spawn + OnSpawned starts the chain from the spawn report, not AFTER BRING UP.
- **Events** (purple chips, **+ Event**) replace the old On killed checkbox. Each `OnEvent` is TarId only and can pulse Force Complete or an order timer. When **Then** is an order (for example Mission Complete), that order is not started by the previous AttackArea / Cover timer — the event is the trigger, and the tree line from the command is broken. Vehicles, fixed objects, and ships: OnDamaged, OnKilled, OnMovedTo, OnSpottingStarted, OnTrailerKilled, OnTrailerDamaged, OnTrailerAttached, OnTrailerDetached, OnRadarRequestAirSupport. Aircraft: OnPilotKilled, OnPilotWounded, OnPlaneCrashed, OnPlaneCriticalDamage, OnPlaneDestroyed, OnPlaneLanded, OnPlaneTookOff, OnBingoFuel, OnBingoMainMG, OnBingoBombs, OnBingoTurrets, OnPlaneGunnersKilled, OnDamaged, OnKilled, OnMovedTo, OnBingoCargo.
- **Waypoints** — **speed** (km/h), **altitude**, and **priority** (Low / Medium / High). Count comes from **Goto WP** orders (one order per hop; **New** adds the next). Speed defaults to 90% of the slowest unit’s cruise, rounded to 10 km/h; you can set any value (the editor does not clamp to 10 km/h). Path hops with no offset are spaced **4000 m** north of the origin. A CAP or strike from **+ Mission** places its own diamond, initial point, and return-to-base. Other hops can still be moved by hand in the editor. WP 1…n are map objects with **Area 300 m** for aircraft and **100 m** for ground-only groups. There is no leftover **WP DELAY**; unused AttackArea timers are not written as orphans. **Altitude** is **0 m** for ground units. For aircraft it follows the first plane’s spawn height until you enter a value; a Goto WP order can override that hop the same way. **Priority** is listed on each Goto WP chip and written to that waypoint MCU (Medium by default). A **Goto WP** order also has its own **Speed**: it follows the template's waypoint speed until you enter a value, and the chip shows it (for example **280 km/h**). Slow the lead of a large formation on a leg (well under top speed) so wingmen that fell behind can close up. FAILSAFE times use each leg's own speed. Time on Target stacks under the waypoint or attack it belongs to; events and reports stack on top.

### Generated names (do not rename)

- `ENABLE / PULSE IN` — Mission Begin and Army Generator fire this; it pulses `Zone IN`. Repeat spawn also fires it from Zone Out so the next visit can start immediately.
- `PULSE OUT` — `Zone IN` starts this (0.1 s) after **Zone Out ReActivate**. Checkzones must be activated (if off) and then pulsed before they evaluate.
- `Zone IN` — Closer = 1. Visual range from group center. Deactivates itself, activates Zone Out, pulses **PULSE OUT**, and pulses **MISSION BEGIN** / **SPAWN UNITS** (a timer, then the MCU). Repeat spawn also re-enables **DeathCount**.
- `Zone Out` — Closer = 0. Always pulses **MISSION END** (cleanup), **DeathCount Deactivate**, **Zone In ReActivate**, **ENABLE / PULSE IN**, and **Reset Counter**.
- `DeathCount` — repeat spawn only. `OnKilled` from every unit, aircraft included. When the count is full, **COOLDOWN** starts. It does not pulse **MISSION END** — cleanup waits for Zone Out so a dogfight is never cut short.
- `ALL DESTROYED` — one counter for the flight when any aircraft uses Then **All destroyed**. CAP and Strike add **OnKilled** on every attacker. **Counter** is how many of those events exist. **Dropcount** is 0, so it fires once. It pulses **MISSION END**.
- `Reset Counter` — repeat spawn only. 0.5 s after Zone Out; pulses **Modifier Set Value**.
- `Modifier Set Value` — repeat spawn only. `MCU_ModifierSetVal` (`ParamIndex` 0, `Data0`–`Data3` = 0) writes 0 onto **DeathCount** so a partial wipe cannot fire **COOLDOWN** early on the next visit.
- `COOLDOWN` — pulses **Trigger Spawner**. Time is 0 unless Spawn and **Allow multiple spawns** (then the minutes you set, default 5).
- `MISSION BEGIN` — timer, then Activate Units (was named ACTIVATE UNITS).
- `MISSION END` — short cleanup hub. Exclusive completion hook.
- `MISSION END ORDERS` — Force Complete (Priority high). Loaded groups that still carry an RTB-on-zone-out order also get **RTB DELAY** then that group’s RTB waypoint (`RTB East n` for DPRK, `RTB West n` for NATO). One AI order at a time.
- `DELAYED END ORDERS` — deactivate units (60 s after Zone Out when RTB is used, otherwise 2 s). Spawn mode then runs **DELETE DELAY** and **Trigger Delete**, object-linked to each unit's entity (the unit block index is ignored). Activate mode does not write those two MCUs: the same units have to come back when the zone fills again.
- `Units`, `Orders`, `Waypoints`, `Logic`

Copies park at **40000, 40000**. Move the whole group in the editor.

---

## Automatic Fighters

### Intended use

Build a linked N-pack of random AI fighter flights for Korea: several groups on the map, only one “live” at a time through NodeGates, each group internally randomizing which flight spawns. Use it for CAP, intercept, or roaming fighters that recycle after the cooldown timer. The reinforcement timer is off.

You do not need to load a file. The built-in 3-pack supplies `NodeGates` and `RTB - 1`. **Group 1** is rebuilt on generate from Template Builder pair logic (OnSpawned → AttackArea / Cover, events → Mission Complete, AI RTB off) plus the randomizer and the timers you set here. Optionally load a custom Automatic Fighters file if you have changed NodeGates.

### Add DPRK fighters / Add NATO fighters

**Add DPRK fighters** or **Add NATO fighters** (header, by the pack's country) places the pack you set up here in the zone of its country's side (DPRK or NATO) and lists it on **Forces** under Automatic fighters. No file is saved; **Export Base Map** writes it. **Groups at once** and **Fill AO** (in **Pack**) set how many packs it places. On Forces the pack is a card with its fighter icon, side, aircraft mix, packs and groups; **Remove** takes it off (**Ctrl Z** brings it back) and **Reposition** places it again. **Load DPRK…** / **Load NATO…** under the cards place a saved Automatic Fighters file. One set of automatic fighters is placed at a time, of either side. While fighters are placed the header button reads **Replace placed fighters** and its tooltip names what it removes; Load DPRK… / Load NATO… replace them too (**Ctrl Z** brings them back).

### What you set in the app

The page has one column on the left: **Pack** (Linked groups, Flights, Max in a flight, Groups at once, Fill AO), then aircraft types, country, altitude range, timers and the custom pack template.

- **Linked groups** (1–10) — clones of Group 1, chained through NodeGates.
- **Flights** / **Max in a flight** — how many randomizer slots and aircraft per slot. Sizes are spread (for example 4 flights × max 4 is not always 4/4/4/4).
- **Aircraft types and skill** — flights cycle through the checked types. Skill is 0–4; lead is never below wingman.
- **Country** — 501 / 502 / 503 / 601. This also sets the Zone In / Zone Out plane coalitions: DPRK `[1]` for the 500-series, NATO `[2]` for 601.
- **Cooldown, Delete orders** (seconds) — timers inside each group. Reinforcement is off.
- **Altitude min/max** — 1- and 2-ships spread between min and max. Each complete 4-ship finger-four is 2 low / 2 high (~2000 m). Leftover odd ships and trailing incomplete pairs stay low (3-ship all low, 6-ship 4 down 2 up, 8-ship 4 down 4 up). Low cover sits in a 500–1500 m band that rises with max altitude. Wingmen stack 25–50 m on their lead.

Each flight is one randomizer slot, placed as a finger-four (Inverted Vee) like Template Builder. A pair is Independent + Cover (lead AttackArea, wing Cover). A leftover singleton and every extra pair lead also get their own AttackArea from OnSpawned. Events (critical damage, wounded, bingo MG, bingo fuel) pulse **that plane’s** Mission Complete: Force Complete, then its RTB waypoint, then deactivate after the **Delete orders** delay. The rest of the flight stays on station. `Zone IN` is 16 km, `Zone OUT` is 35 km, AttackArea is 30 km air for 600 s — same as the original pack.

### Pack preview

The center shows what Generate will build, without writing anything:

- The linked groups as cards joined by NodeGate links. Generate parks them on the 10 km grid from 40000, 40000.
- **Group 1 · flights** — one row per flight. **Flight** is the lead's tactical colour and number (Red 11, Blue 21, …), so every flight in the pack has its own name. **Role** counts the AttackArea leads and Cover wingmen. **Aircraft** and **Altitude** can be changed right in the row: the number of aircraft in that flight (1–8), the low element's altitude, and for a complete 4-ship the high pair's altitude. A wingman keeps its 25–50 m above its lead. An edited flight shows **Reset**; **Reset all flights** goes back to what the pack settings give. Every linked group copies Group 1, so an edit applies to all of them, and Add to Forces and Generate write it.
- The altitude strip runs from the minimum to the maximum altitude, with one tick per flight at its low element. When names would overlap, some are left out; hover a tick to see its flight, type and altitudes.

With no aircraft type checked there is nothing to preview, and Generate stays off.

### Required template structure (custom pack)

A custom file must already be an **Automatic Fighters** group:

- A group named **`Group 1`**
- A waypoint named **`RTB - 1`**
- A group named **`NodeGates`**

If those are missing, the app rejects the file. Leave the custom template unloaded to use the built-in pack. Group 1’s internals are replaced on generate; NodeGates is what a custom file is for.

### Hooks written into Group 1

These names are created on generate so NodeGates can clone the group. Do not rename them after export if you plan to generate again from the same file.

**Spawn / enable path**

- **`ENABLE / PULSE IN`** — NodeGates `nIN - ENABLE` targets this together with **`Enable Spawner`**. This is the pulse that starts the group’s spawn chain.
- **`Enable Spawner`** — enables `Zone IN`.
- **`Disable Spawner`** — NodeGates `nIN - DISABLE` targets this together with **`Delete Orders`**.
- **`Delete Orders`** — cleanup when the group is closed (`MISSION END`).

**Randomizer (inside Group 1)**

- Group **`Randomizer`** — equal-odds waterfall at **0.5 s** steps (`Random i:pct%` → `Out i` → `Spawn i`). 100 ms is too tight for IL-2.
- **`Spawn 1` … `Spawn N`** — one spawner per flight.
- **`DeathCount`** — one counter per flight; a full wipe starts **COOLDOWN**, which pulses the randomizer so a new flight can appear while the player is still inside.
- **`CLEANUP n`** — Mission Complete for **plane n** only: Force Complete → **RTB DELAY n** → **RTB Plane n** (same point as `RTB - N`), and **Delay Delete n** → deactivate that plane and tick that flight’s **DeathCount**. The rest of the flight keeps flying. When the whole slot is gone, DeathCount starts **COOLDOWN**.

**NodeGates timers** (pattern copied from group 1)

- `{n}IN - ENABLE` / `{n}IN - DISABLE`
- `{n}OUT - ENABLE` / `{n}OUT - DISABLE`
- Fan-out timers that enable/disable the **other** groups’ IN cells so only one pack group is live.

When one group’s zone fires, NodeGates disable the other groups’ inputs. When that group finishes, outputs reopen the others.

### After generate

Import the N-pack. The save name and the group title follow the country you picked (`USSR_Fighters_Random_3pack.Group`, `USA Fighters 3pack - Linked`, and the same for DPRK / PRC). Move **Group 1 … Group N** (and their RTB waypoints) onto patrol areas. Leave NodeGates linked. Do not duplicate the pack again by hand inside the editor — generate a new file here if you need a different N or mix.

---

## Exclusive Activation

This is **Activation › Exclusive**.

### Intended use

This mode is for complex mission profiles designed outside this utility. A strike built in Template Builder is already exclusive when you place it on the map: its target is chosen there, under **Missions**.

Load two or more complete plans (typical case: preplanned bomber streams, but any Plane / Vehicle / Ship group works) so **only one plan can trigger**. When a start checkzone fires, the other plans’ start zones close. When that plan’s **end timer** fires, the other zones reopen.

Use this when several scripted packages would otherwise all go if a player flew through every corridor.

Copies park on the 10 km grid from 40000, 40000 so you can sort them, then place each plan on its real route — unless you tick **Export in place**.

### What you set in the app

- **Add templates…** — one `.Group` per plan, or a generated **Exclusive Activation** file. A pack is detected automatically: each original plan is listed, NodeGates are stripped, and **Export in place** turns on so positions stay where you placed them. The header then reads **Editing** and the pack's name until you generate. Loading a generated pack this way lets you add a plan and write it back in place: add another template afterward to insert a new plan into that developed group. **Add again** duplicates a slot (same file, second copy). **Remove** takes a plan out; undo it with **Ctrl Z** or the status bar's **Undo**.
- **Export in place** — leave groups at their current X/Z (do not park on the grid). Use this when regenerating a pack you already placed in the editor.
- **Targets** — not chosen here. Put a Template Builder strike on the Map, under **Missions**. Generate writes the plans where they already sit.
- For each plan, tick the **start checkzones** this plan should open and close.
- Pick the **end timer** that means “this plan is finished.”

Each plan card shows **Ready**, or what the plan still lacks: **⚠ Checkzone** (no start checkzone selected) and **⚠ End timer** (no end timer). **⚠ Check** means both are picked but one of them is wired in a way that warns (see below). While a plan lacks something, the status bar names the first one, for example "Plan 2 has no end timer", and **Export Exclusive Pack** stays off.

The app finds start zones and end timers by name (see **Naming** below) and warns when a zone or timer is wired incorrectly. Fix the template in the editor if you see a warning; do not ignore it.

### Naming

Name the MCUs like this so the app selects them for you:

- Start checkzones: `Zone IN` or `MISSION START`
- End timer: `END` or `MISSION END`

Names are matched without regard to case. Other names work too; you then pick them by hand.

### Required MCUs in each template

The file must contain at least one **`MCU_CheckZone`** and one **`MCU_Timer`**. Prefer also **`MCU_Activate`** and **`MCU_Deactivate`** so NodeGates can clone real prototypes.

#### Start checkzones (triggers)

**Recommended names (auto-selected):** `Zone IN` or `MISSION START` (case-insensitive).

If the template has several checkzones (for example a B-29 corridor with multiple Zone INs), select every zone that should count as “this plan started.” Multiple Zone INs in one template are still **one plan**.

Each selected zone should be:

1. **Distance Type = Closer** (`Closer = 1`). Farther/unset zones will warn.
2. **At least one coalition list** filled: `PlaneCoalitions`, `VehicleCoalitions`, `ShipCoalitions`, or `CountryCoalitions`.
3. **Targets** that eventually reach an **`MCU_Activate`** or **`MCU_Spawner`** whose **Objects** include the plan’s units (Plane / Vehicle / Ship, or their `LinkTrId` entities).

The generator appends a target from each selected zone to that plan’s NodeGates **OUT DISABLE**, so firing the zone closes the other plans.

#### End timer (completion)

**Recommended names (auto-selected):** `END` or `MISSION END` (case-insensitive).

Also recognized if you have not renamed yet: `Delay Delete`, `MISSION CLEAN UP` (and names that start with `MISSION CLEAN UP`). Any timer that already targets a Delete/Deactivate of the units can be picked from the dropdown.

The end timer **must target** an **`MCU_Deactivate`** and/or **`MCU_Delete`** whose **Objects** list **every** Plane / Vehicle / Ship in the template (by object Index or `LinkTrId`). A partial list warns: leftover aircraft will keep flying and the mutex will reopen while the first plan is still alive.

The generator appends a target from the end timer to that plan’s NodeGates **OUT ENABLE**, so completion reopens the other plans. It also appends **`{n} WINDOW OFF`**, which deactivates the 3 hour window below so a finished plan cannot fire that window later.

### What the generator adds

A **`NodeGates`** group with, per plan:

- `{n}IN - ENABLE` / `{n}IN - DISABLE`
- `{n}OUT - ENABLE` / `{n}OUT - DISABLE`
- Fan-outs to the other plans
- Activate/Deactivate MCUs that open and close **this plan’s selected checkzones**
- `{n} WINDOW` — 3 hours (10800 s). The plan’s trigger checkzone starts it. It pulses that plan’s end timer, which cleans the flight up and reopens the other plans.
- `{n} WINDOW OFF` — the end timer deactivates `{n} WINDOW` when the plan finishes on its own.

You do not add NodeGates by hand. Do not rename those generated timers.

### Language files

If the template has icon or subtitle LC indexes, keep `.eng` (and other language) files next to the `.Group`. The app copies them beside the output. If they are missing, re-export the template from the editor; the editor will not invent sidecars on a later resave of the generated pack.

---

## Army Generator

### Intended use

Scatter many copies of ground (or naval) templates. By default a **mutex waterfall** activates an exact count at mission begin and **deletes** losers. Tick **Spawn all copies (no randomizer)** so every copy starts with its own Mission Begin — no waterfall.

Two submodes:

- **New from templates** — clone raw unit templates onto the parking grid, then you place them by hand in the editor.
- **Rework existing** — load packs you already placed and exported, keep world positions, rebuild the randomizer (and optionally merge several packs).

Use this for recon columns, AAA, armor, infantry, trains, shipping — a random subset, or a full army when spawn-all is on.

### New from templates

1. Choose **DPRK** or **NATO** to swap the type-icon colors on this page (red vs teal). Map **Place DPRK / Place NATO** still picks which coalition parks along the front.
2. Select a type icon (**Ship**, **Armor**, **Supply**, **Artillery**, **Infantry**, **Train**, or **AA**) as the default for newly added files. The **Import new templates as** row holds those type buttons (hover one for its name). Each imported template then keeps its own type — click a type button on its card to change it. A file that contains `Train` objects is imported as **Train** even if another type is selected. A file whose vehicles are all infantry squads is imported as **Infantry**. A file whose vehicles are only anti-air (flak or light AAA, with no other vehicle class) is imported as **AA**. Ship parks on water; Train parks on railroad; Armor / Supply / Artillery park on open ground. Infantry parks on dry land (not water), stays in the 10 km front band, prefers cover, and faces the closest objective (or the front when none is marked). AA parks in a clearing around an enemy objective, an enemy strike target, or a concentration of friendly units. Map draws that same type for placed units (DPRK or NATO artwork by coalition; infantry uses `assets/EasternInfantry.svg` / `NatoInfantry.svg`; anti-air uses `assets/EasternAA.svg` / `NATOAA.svg`).
3. **Add templates…** or **Add folder…** Each template gets a card: side marker, `{n} · {name}`, **Remove**, and a line with the file name and what it holds (`T34_Column.Group · 6 vehicles`, `Rail_Wonsan.Group · 1 train, 2 blocks`; zero counts are left out). Under **Zone In checkzones**, tick the checkzones that start the copy: one named `Zone IN` is marked (suggested). A card warns until at least one is ticked. **Remove** takes a card off; **Ctrl Z** or the status bar's **Undo** brings it back.
4. In **Army mix** (middle of the page), set **Total copies** (**max 64**). Optionally tick **Spawn all copies (no randomizer)** so every copy starts. Otherwise set **Activate ratio** (shown as a percent, e.g. 60%). DServer often fails when too many random units fire at once — stay **under 30 random units in the whole mission** (this pack plus any others) unless spawn-all is on.
5. Set **Influence** per template in the same Army mix table — share of the copies created (e.g. two types at equal influence and 10 copies → 5 placed each). Activate % then runs **inside each type**, so 5 copies at 50% is **3 live**, not half of the whole pack. Each row shows the type icon, placed and activate (or spawn) counts. You can change a template’s type after import by clicking its type icons.
6. **Start delay (s)** — wait this long after Mission Begin before the first type chain (default **0**). Use this when several Army Generator groups sit in the same mission so they do not all fire at t=0. Both delays sit in the collapsed **Timing** section (summary `Start {s} s · {ms} ms apart`). With spawn-all on, the section still shows but its sliders are off: timing applies only with the randomizer.
7. **Delay between groups (ms)** — after the start delay, each following type waits this long (default **500 ms**) so MCU load does not spike.
8. Optionally **Keep loaded positions** if you already placed the source file (Army Generator will not park copies on the 10 km grid; Map **Place DPRK / Place NATO** from those templates is disabled). You can still **Load DPRK… / Load NATO…** on Map to bring a saved army group in with or without repositioning.
9. **Export Group**, or **Send to Forces › Units** to put the army there without saving a file, or leave Keep loaded positions off and **Place DPRK / Place NATO** on Map (Army Generator mix, one coalition at a time). To keep DPRK and NATO independent, generate each army as a `.Group` here, then load those groups on Map.

The center shows **Army mix** first (Total copies, Activate ratio, and one row per template: type icon, name, Influence, Placed, Activate) with the line `{live} of {placed} copies will activate.`, then the **Parking grid** preview. Each copy in the grid is drawn with its template's type icon; copies that stay inactive are faded. Each type parks in its **own** square on the 10 km grid (2×2 for 4 copies, 3×3 for 9, …) so you can sort by type, then drag copies onto the map. Map placement along the front is the other path: specify types here, then place on Map.

### Rework existing

1. Place copies in the editor, export the group.
2. **Add packs…** (you can add several packs; types combine).
3. Tick the **Zone In** checkzone on each type (the one named `Zone IN` is marked (suggested)). **Influence** here is that type’s activate percent (how many of the copies already on the map will win). Copy mix, at the bottom of the center, lists on-map and activate counts per type.
4. The top slider can push the same percent onto every type.
5. **Start delay (s)** and **Delay between groups (ms)** work as in New from templates.
6. **Export Group** writes a **new** file (it does not overwrite the one you loaded).

Detected copies are grouped by name after stripping editor suffixes like `[3]` or `*3*`. Stay **under 30 random units** in the whole mission.

### Spawn all copies (Rework)

Use this to turn an existing Random Ground Units pack into ordinary always-on groups (for example a 17-of-40 pack that DServer cannot handle).

1. **Add packs…**
2. Check **Spawn all copies (no randomizer)** (the same box as in New from templates).
3. For each type, pick the MCU **Mission Begin** should fire:
   - Prefer a **timer that targets a Closer checkzone** (`Closer = 1`, usually `Zone IN`).
   - **`ENABLE / PULSE IN`** is that timer on a well-authored template.
   - You can pick the **checkzone** itself if you want Mission Begin to pulse that zone directly.
4. **Export Group** writes a new group with **no** `Recon Randomizer`. Every copy starts. Clone Mission Begins are re-enabled and retargeted.

Do not keep the randomizer in the same mission as this always-on export of the same copies.

### Required MCUs in each unit template

The file must contain at least one **`MCU_CheckZone`**.

#### Zone In (required)

**Name:** `Zone IN` (case-insensitive). Select it in the UI so the app knows the group is valid.

This is the proximity / trigger zone that becomes live when that copy **wins**. The randomizer does **not** activate the zone with `MCU_Activate` directly.

#### ENABLE / PULSE IN (required for a win)

**Name:** `ENABLE / PULSE IN`

On a win, the randomizer fires this MCU (same as a Mission Begin target in a well-authored template). That pulse should enable `Zone IN` and the rest of the unit’s start chain (icons, subtitles, spawn, waypoints).

If the template has **no** Mission Begin targets **and** no `ENABLE / PULSE IN`, generate fails.

#### Mission Begin

A well-authored template has **`MCU_TR_MissionBegin`** targeting `ENABLE / PULSE IN` (and only the start chain you want at t=0 when the group is used alone).

**Important:** IL-2 often fires Mission Begin even when `Enabled = 0`. The generator **disconnects clone Mission Begins** (empties their target lists) so copies do not all start, and so HUD / End Mission are not broken. Subtitle MCUs are left as you authored them.

Do not re-link those silenced Mission Begins in the editor.

#### Winner / loser behavior

- **Winner:** randomizer timer (last in the chain is 100%) fires `ENABLE / PULSE IN` → `Zone IN`. A win **deactivates the remaining Outs** in that type’s waterfall so a later 100% timer cannot also fire.
- **Loser:** the copy is **deleted**.

#### Other useful pieces (not renamed by the app)

- Vehicles / ships / blocks / planes you want in the copy
- Delete / deactivate for the unit’s own end-of-life, if you need it
- Icons and subtitles (see Language files)

The generated group **`Recon Randomizer`** owns **`Recon: Mission Begin`**, waterfall timers, and **`Randomizer:DELAY`** (start delay and/or between types). Do not hand-edit that group; re-run Rework instead.

### After generate (New)

Import, then **move copies off the parking grid** onto the map. Keep each copy’s internal MCUs together. Export and use **Rework existing** if you change the mix later.

---

## Airfields

### Intended use

Freeflight missions from the Task Editor include a **player aircraft** and single-player graph (takeoff helpers, music, objectives, tiny player-out bubbles). Multiplayer does not use that. **Export Clean Airfield** strips the player and the SP logic, then retargets the proximity checkzones that were object-linked to the player, so the field can sit in an MP mission as AI + blocks + friendly-plane zones.

Airfields has two sub-modes, in the header. **Airbases** has two columns: the fields in the map area (and your air starts) on the left, and the selected field's coalition and **Field spawn** aircraft (or the selected air start) in the middle. **Harvester** holds the harvest tools on the left, **Airfields ready to use** (every airfield file in the database folder, with **Refresh airbases**, **Restore preloaded** and **Add airbase…**), the Korea fields still to harvest and the harvest log in the middle, and what Generate will change in the selected airfield on the right.

### Shipped airfields

The harvested airfield database ships inside the utility. When the Korea install has no `Template\MP Airfields` folder with airfields in it, the shipped set is unpacked to `%APPDATA%\IL2MissionUtility\MP Airfields` and used from there, so a new install does not have to harvest every field again. **Restore preloaded** also copies any shipped airfield that is missing from the current database folder; files already there are never overwritten.

### Airfield database (automatic harvest)

Use this to collect many airfields without the mission editor; it is the automatic way to get the file. It sits under **Harvest automatically** on **Airfields › Harvester**; the log appears in the middle. While **Watch for new airfields** is on, harvests also run when another tab is open; their messages appear on the Airfield tab's status bar. Every time you start a Freeflight, the game rewrites `data\Missions\_gen.mission` with the whole generated mission. The harvester reads that file directly.

1. Check **Game Missions folder**. It is filled in when the Steam or standalone install is in its default place; otherwise **Browse…** to `…\data\Missions`.
2. Pick a **Database folder** (default `References\Airfields`).
3. Tick **Watch for new airfields**.
4. In game, start a Freeflight from an airfield, then quit back to the menu. Pick the next airfield and repeat. Each flight adds a line to the log.

For each flight the harvester:

- copies the untouched mission (and its language files) to `raw\` with a UTC time stamp, before anything else;
- finds the airfield nearest the player plane and keeps everything within **Radius** (default 4000 m) that is not closer to another airfield, plus logic linked from it up to 20 km away (approach icons);
- removes the player and single-player logic (as below) and any AI planes (tick **Keep AI planes** to keep them);
- saves `<Airfield name>_<country>.Group` with its language files. The Map tab imports every one of those groups into each base map. `catalog.Group` is the index and is not imported. The same files are listed under **Airbases** on this tab;
- updates `catalog.Group`, one `AirfieldRecord` per airfield and country: position, footprint, taxi-graph node count, approximate runway axis (heading from grid north and length, from the taxi graph), vehicle/block/logic counts, map, date, and which raw file it came from;
- adds any new aircraft, vehicle or object type to `models.tsv`.

Harvesting the same airfield and country again replaces its group and catalog entry. Capture a field once per side if it is dressed differently for each.

- **Harvest current** reads the file that is there now (the watcher ignores a file that existed before it was switched on).
- **Harvest a file…** reads any `.Mission`. With no player plane in it, every airfield in the file is harvested.

### Several airbases

**Airbases** lists the airfield groups that can go on this map (Harvester lists every file in the folder). **In the area** are the ones inside the map box. A field just outside that box is left off the list and is not written into the base map. Scenery still uses the extra 10 km. Those airbases are split by the front the Map shows — the line you drew, or the dated front for the strip date (locked or cleared lines too): **DPRK** is north of the line, **NATO** is south of it, and a pocket is listed with the side that holds it. The selected field shows **Airfield side — NATO · determined by front** (or **· manual override**). Changing its **Friendly checkzones** or **New aircraft side** puts it on that side's list and keeps it in play there, whatever its file's country. A field inside a salient is listed under both, and either country's file can be placed. Elsewhere, a harvested file whose country is on the other side of that line is left out, and it is not written into the base map. Only when the Map has no front line at all is the 38th parallel used. **Data required** means that airbase has no harvested runway group, so aircraft cannot be placed on it. **Use front assignment** clears a manual override. Select one to set its friendly coalition and its **Field spawn** aircraft. When the map box changes, the selection moves to a field inside it (or clears), so a field outside the area is never the one Export Clean Airfield cleans. Each aircraft has a **Name**. It is filled in from the start and the load (`At ramp - Strike 2`, `In air - Long range`). Type over it to keep your own words. Clear the box to go back to the automatic name. A name you typed is read back when a map or mission is loaded. Each airbase keeps its own list. **Export Clean Airfield** still cleans the airbase that is selected. When a base map is generated, an airbase that has aircraft in its list is written with that field spawn; an empty list still moves its ramp to the hold-short. The runway end comes from the wind on the Mission tab: the aircraft take off into that wind. The nose points at the runway, so when the taxi graph has a pad on the right, a right turn from the ramp faces into the wind. Calm wind (0 m/s) keeps the end nearer the buildings. **Refresh airbases** reads the folder again after a harvest.

**Single player start.** Open an aircraft in a Field spawn list or an air start and tick **Single player start**. The list entry stays as it is for multiplayer, and the base map also writes one aircraft of that type, active at mission start and flown by the player (AI level Player, `AILevel` 0). On an airbase it sits on the field-spawn spot at the hold-short, engine running or off as **Start** says; on an air start it is in the air at that aircraft's altitude (at least 100 m above the ground), facing the air start's heading. There is only one in the mission: ticking another clears the first, and the status bar names the start it was taken from. The aircraft's header ends with *Single player start*. An airbase outside the area does not write it, and the export notes say so. A base map or mission loaded back ticks the box again.

### Source file (manual, one airfield)

In the IL-2 map / mission editor:

1. Open a **Freeflight** mission.
2. Take the airfield from the generated **`_gen.mission`** file — **not** a `.Group` you authored by hand.
3. Select the field and use **File › Save Selection to File** (it may be inside a `Group` wrapper or as loose blocks at the root).
4. **Load airfield…** here.

**Harvester**'s right panel then shows what Generate will change: **Removed** (player aircraft with their country, the AutoRemove subgroup, the count of player / SP graph objects), **Relinked** (the checkzones that get the friendly-plane coalition) and **Kept** (vehicles and ships, AI aircraft, blocks, checkzones). Above it are the airfield's name, layout and origin.

### What you set

- **NATO `[2]`** — USA / UN fields (default). Matches Seoul AFB friendly-plane checkzones.
- **DPRK `[1]`** — USSR / DPRK / PRC fields.

### What the cleaner does (no special names required)

There are no “name this MCU” hooks. Behavior is structural:

**Removed**

- Player `Plane` objects (`AILevel` / player flags as exported) and their `MCU_TR_Entity`
- The **`AutoRemove`** subgroup, if present
- MCUs object-linked to the player except large proximity checkzones
- Tiny checkzones (**radius under 200 m**) that object-link the player (SP “player out” bubbles)
- Nearby Mission Objectives, icons, and subtitles in the player orbit (~2.5 km)
- The rest of the single-player graph hanging off those nodes (takeoff, music, etc.), without deleting ordinary vehicles, ships, AI planes, or blocks

**Kept, but retargeted**

- `MCU_CheckZone`s that object-linked the player and are **not** tiny bubbles: the player id is dropped from **Objects**, and **`PlaneCoalitions`** is set to NATO `[2]` or DPRK `[1]`

AI aircraft, vehicles, ships, blocks, and normal field checkzones stay.

If no player aircraft is found, the file may already be cleaned; Generate then only rewrites the group.

### After Generate

Import into an MP mission. Confirm friendly-plane coalitions on the field’s checkzones. You still place spawners / ramps in the editor as usual; this mode does not add MP spawn logic.

---

## Map

### Intended use

Build a **base map** for a Korean War date: the front, areas of influence, the AO outline, attack arrows you draw, automatic fighters you place, and the airfield/block groups you choose to stamp in. The preview also shows major battles and the suggested front for that date so you can plan; those battle markers are **not** written into the group.

Towns and buildings are **never** written as map icons. Airfields and scenery blocks come only from `.Group` files you add (for example `References/K13 AFB_mp.Group`). Fronts and faction territory come from the built-in 1950–1953 snapshots. Line styles follow IL-2’s Attack / Defence / Zone types so they read like NATO military map symbols (FLOT, assembly areas, axes of advance).

### What you set

- **Tools** — the strip left of the map holds seven tools, also on keys **1–7**: Select AO / move units, Draw front, Salient, Attack arrow, DPRK objective, NATO objective, and **Eraser** (7, shown under Attack arrow). Click or drag the eraser over an arrow, salient or objective to remove it; touching the front line clears the front, as Clear front does. Under the air starts, **Clear all arrows** and **Clear the front line** do the same as the Period tab and date strip buttons. Each tool's key sits in the corner of its button. One tool is active at a time; the banner over the map and the status bar name it and say how to use it. **Esc** drops a half-drawn salient or arrow, the points of a front drag still under way, or a unit WP pick, and returns to Select; a finished front stays. Picking another tool drops a half-drawn line the same way. An objective tool returns to Select after one placement; hold **Shift** to place more. Leaving the Map tab puts the tool down. **Ctrl Z** undoes the last action, whatever it was: a unit or waypoint move, a drawing, an eraser stroke, or a **Clear** / **Remove**; the status bar and the Undo button's hover say which. **Ctrl Y** redoes it. When a unit and one of its waypoints sit on top of each other, a drag or click takes the unit; zoom in to grab the waypoint. The right dock has four tabs: **Period** (date, battle focus, suggested aircraft, clear drawn marks, Warden icons), **Layers** (fighters, objectives, units, **Show Bullseye**), **References** (with the number loaded) and **Terrain**.
- **Terrain** (fourth dock tab) — measured ground heights. **Height store** shows how much of the map's land is measured. Those heights are built into the utility. A newer file at `%APPDATA%\IL2MissionUtility\terrain\korea_100m.hgt` is merged on top when it exists. **Export survey pass…** writes 390 625 Helper Input probes (`MCU_H_Input`) 800 m apart over the whole map, 256 per file. **Export AO tiles…** writes the 100 m probes for each 224 × 224-node tile the AO touches, in the same 256-probe files. Import one file in the mission editor, select all, **set to ground**, save, then **Import snapped…** here. A file saved without set to ground is refused. **Learn from mission…** also keeps the snapped height of pinned ground units in any mission you ran set to ground on. **Coverage** shades each tile by how much of it is measured; **Relief** colours measured ground by height with hillshade. With either layer on, the map shows the ground height under the pointer. **Apply terrain heights on export** (on by default; turn it off for this session to keep authored heights) puts ground units and their waypoints on the measured ground plus a margin, parked planes just above it and ships at sea level, for Template, Exclusive Activation, Army Generator, Map and Automatic Fighters exports (not Airfield). Units already on the ground keep their height; where the terrain is not measured, units keep their height and the export status lists them. The same actions exist on the command line: `--probe-survey`, `--probe-ingest [--learn]`, `--probe-status`.
- **Year** (1950–1953) and **Season** (early spring, late spring, summer, fall, winter). Jump to the first dated mark in that year/season. The mark title and note describe that date (38th Parallel, June invasion, Inchon to the Yalu, Chosin, Hungnam, Ripper, MLR, Triangle Hill, Pork Chop, armistice DMZ, …).
- **Front date** slider — a **non-uniform** dated timeline: week-to-week in early 1950, month-to-month through mid-1951, then seasonal after the MLR. Drag interpolates the preview between adjacent marks. **Export Base Map** uses the nearest mark (not a coarse season average). **Left/Right** arrow keys step one mark; **Home/End** jump to the first/last date. The slider is a full-width row so you can hit a specific interesting date.
- **Editor map** — the selected date recommends the IL-2 landscape to load (Spring / Summer / Autumn / Winter + year), for example `Editor map: Winter 1950 (IL-2 landscape)`.
- **Korea map** — the opening view paints one small picture of the editor map (`References/MapCapture/lod0/korea_editor_map_extents.png`), so the first frame stays responsive and the map edges match the editor. Zooming in uses the low-detail editor tiles, then the high-detail tiles. Without that capture, the low-quality image is used until you zoom, and the high-resolution image loads only then. Without the close-up photos, zoom stops at 12× (48× with them); see **Settings › Map photos** for how to get them. **Scroll** to zoom, **right-drag** to pan, or use **− / + / Reset view / Lock AO / Reset AO** at the map's bottom-right. **Lock AO** keeps the box you drew: dragging empty map no longer redraws it, and **Reset AO** stays off until you unlock. Loading a base map can still restore that file's box. With **Select AO / move units** (tool 1), left-drag draws the AO box while it is unlocked. The whole suggested front stays visible (thinner outside the box). The front stays about **8 km south of the Yalu**. DPRK (north) influence continues **past the Yalu** to the north of the box; USA (south) influence never crosses the river. Cities, the Yalu, and the 38th parallel are preview-only.
- **Draw front** — sketch a replacement FLOT **west to east** (left to right) so the line cannot fold over itself. The timeline slider clears it. Consecutive vertices that share the same X/Z are omitted on export so `LineType` 13 (IconId 0) can render.
- **Salient** — click or drag a bulge that leaves the front and returns. A **light** dot shows where the stroke starts on the front; a **dark** dot shows where it will rejoin. Click the dark dot or **right-click** to finish; after that the next start dot follows the new front (including the salient). Strokes are cropped to the AO. Self-crossing strokes are discarded. Export writes **LineType 4** (`SalientReference.Group`: dashed border, hashed infill) in the **opposite** colour of the side it cuts into (into red → blue, into blue → red). Influence is computed from the **base** front, then the salient polygon is subtracted from the side it enters. Use this for Hungnam / Wonsan-style pockets; those dates no longer seed a pocket automatically.
- **Attack arrow** — drag **from tail to tip**. Colour follows the side the tail sits on: DPRK red north of the front, NATO blue south of it. In the file the arrow icon keeps the base-map colours (DPRK RGB **155, 0, 0**, NATO RGB **0, 120, 150**). These arrows are previewed and **exported** as `LineType` 11 (`CorrectedAttack_arrow.Group`). The **second-to-last** icon is titled **Attack**.
- **Undo / Redo** (bottom of the tool strip, **Ctrl Z** / **Ctrl Y**) — Undo takes back the last step on the map history (or drops a stroke still in progress): a unit, waypoint, flight, objective or air-start move, a front click or drag, salient, attack arrow, eraser stroke, or **Clear** / **Remove**. Redo puts it back; doing something new drops the redo steps. **Clear lines**, **Clear salients** and **Clear arrows** on the Period tab can be undone the same way. On the Layers tab, **Clear DPRK** and **Clear NATO** clear only that side's fighters, objectives, or units.
- **Load base map…** — reload a `Korea_BaseMap_*.Group` written by **Export Base Map**. Restores the **AO** box, the exported **front** (as a custom front), **attack arrows**, detached salient pockets, fighter groups at their `Zone IN` checkzones (the packed groups themselves, not rebuilt from Automatic Fighters), and ground / ship groups at their exported positions, headings, and waypoints. Preview objective markers are not in the file, so they are not recreated. Mission objectives from the **Objectives** sub-mode are restored, including which missions are checked and how many of their aircraft must be destroyed. Exclusive Activation plans in the file come back: strikes return to the mission list, and the other plans return to Exclusive plans. Attached salient bulges are already part of the restored front polyline. **Reposition** on a loaded army re-parks along the current front; leave it off to keep the exported layout. Changing the date slider still clears a custom front.
- **Preview vs export** — the map always previews the suggested front (thin outside the AO, full weight inside) and major battles for the selected date. **Export Base Map** writes only what sits in the AO: areas of influence, front lines (including salients, cropped to the box), the AO outline, attack arrows you drew, automatic fighters you placed, units you placed from Army Generator or loaded as armies, and any added reference groups. Objectives, historical battles, cities, the Yalu, and the 38th parallel stay on the preview.
- **Legend** — bottom-left of the map: Front (red line), DPRK and NATO (side markers; DPRK points south, NATO north), AO (dashed blue line). **All layers ▾** lists every layer the way the map draws it: Front line, Salient (dashed), AO box (dashed blue), DPRK / NATO, **Road** (dark red, 50% translucent, from `assets/gamedata/highways.ini`), **Railroad** (black, 50% translucent, from `assets/gamedata/railroads.ini`), Major battle (yellow), Airfield (blue), Linked entity (orange), Block (dark grey). Shipping, objectives and ground units use the same DPRK red and NATO blue. Placed fighters keep the colours drawn in their SVG files. Dots inside the box are bright; the **10 km** margin is dimmer.
- **Fighter CAP** — **Add DPRK fighters** / **Add NATO fighters** on **Automatic Fighters** (or **Load DPRK…** / **Load NATO…** on Forces › Aircraft) places the pack. **Aircraft types** is on Automatic Fighters (icons `assets/EasternFighter.svg`, `assets/NatoFighter.svg`, drawn as authored: DPRK diagonal nose northwest, NATO diagonal nose northeast, ring included) build linked packs from the current **Automatic Fighters** setpoints (linked groups, flights, types, timers). **Load DPRK…** / **Load NATO…** place a saved Automatic Fighters group (the `.Group` from Automatic Fighters, with Group 1 and NodeGates) and draw those same fighter icons. Only one coalition is placed at a time, in the influence area that side controls. Groups stay at least that pack’s **Zone In** radius apart (16 km on the built-in template) and are spread across the whole zone, including narrow parts. **Groups at once** is how many packs share the zone; two groups of a 5-pack is 5 + 5, not one 10-pack, and the two sides get the same count. The **Wave** number sits at the **lower left** of each icon. Tick **Fill AO (up to 8 at once)** to keep the tight Zone In spacing and add packs until the zone is covered or 8 packs are placed; the packs still split evenly between the groups at once. Leave it off to spread only the requested count. RTB waypoints are not drawn on the preview. **Export Base Map** parks each group’s **RTB** on the closer friendly corner of the AO (DPRK north, NATO south; west vs east by the group). With **Select AO / move units**, drag an icon to fine-tune. Packs are written at those positions with NodeGates intact. A loaded file is moved as-is (its groups stay the ones in the file); Place rebuilds packs from Automatic Fighters. Forces lists each placed group.
- **Missions** — a collapsible section on the Layers tab. A strike from Template Builder is already exclusive; it does not go through Exclusive Activation. **Snap target** is one type: tanks, truck routes, rail, ships, airbases, bridges, or dams. **Add mission…** loads a strike `.Group` (it needs AttackArea and Mission Complete), puts the flight on the next unused enemy target of that type inside the AO, and moves the map there. DPRK aircraft start due north of the target; NATO aircraft start to the south-east. Targets outside the AO are ignored. There is no target list on the mission. Enemy airbases are the middle of the runway on a taxi graph (the runway-end nodes), plus AIRFIELDS marks when a field has no taxi graph. Air starts (fakefield) are not targets. A bridge is a span model such as `graphics\bridges\bridge_rw_cptl_075.mgm` from the landscape reference (`bridge_rw` rail, `bridge_rd` road). Dam pieces (`graphics\bridges\dam_…`) are their own target, **Dams**. Pieces of one named dam count as one target. Spans of one crossing count as one bridge. Each objective is used once unless you pick it again. Hold **Shift** and drag the target on the map to snap it onto the nearest one of that type inside the AO; the top of the map says so while a strike is placed. Dragging without Shift marks the target Custom. **Remove** sits under the mission name. The route is drawn with the aircraft, the initial point, and the target; the last waypoint stays on the aircraft. Drag the flight to move only the spawn. The IP stays at least 8 km from the target. A group with more than one flight and more than one AttackArea can put each later flight on its own target; the spawn, the IP, and the waypoints stay one plan. A file that already holds several plans is split onto separate targets. When two or more missions are on the map, Generate writes an Exclusive Activation group so only one plan runs at a time. The parked formation faces the IP. Arrowheads show spawn to IP, IP to the target, then back to the spawn. Right-click a placed mission to remove it. **Export Base Map** writes each strike at those positions, with WP 1 on the IP and WP 2 on the start. AttackArea is high priority. If two Zone In checkzones land on the same point, the later one is moved 100 m. If the target is within 3 km of enemy tanks, trucks, trains, or boats, and that object is closer than a bridge, dam, or airbase, Attack Ground Targets is turned on. A bridge, dam, or airbase sets AttackArea to Attack Ground only (Attack Ground on, Attack Air and Attack Ground Targets off). A note at the bottom says so when those flags were not already set that way.
- **Warden icons** — four markers for Warden: a **Bullseye** and a **Home Plate** for each side. When the AO is set, both Bullseyes sit at the centre of the AO and each side's Home Plate sits on the middle of the longest runway that side holds inside the AO (the airbases the Airfields page lists in the area, on the side they are listed under). A side with no field with a runway in the AO gets its Home Plate on its own edge of the AO (DPRK north, NATO south) and **Export Base Map** notes it. With **Select AO / move units** (tool 1), drag any icon to move it; each drag is one **Ctrl Z** step. The two Bullseyes start on top of each other: grab the left half of the marker for DPRK and the right half for NATO. Setting a new AO lays all four out again; **Reset Warden icons** (Period tab, under **Warden**) does the same for the current AO. The Period tab also says where each icon came from (AO centre, which field and its runway length, or moved). **Load base map…** puts the icons back where the file has them. Each Bullseye also shows its range rings to scale on the map, in its side's colour, with the range at the top of each ring once the ring is big enough to read. On the map the marks keep the side colours; the exported Bullseye is a muted grey-brown (see Output). Untick **Show Bullseye** on the **Layers** tab to hide both Bullseyes while you work (they cannot be dragged while hidden; the Home Plates stay); they are still exported. Untick **Warden marks** in **Settings** to leave all four out of the map and the file.
- **Objectives** — **DPRK** / **NATO** markers (`assets/EasternObjective.svg`, `assets/NatoObjective.svg`). Pick tool **5** or **6** (or **DPRK · n** / **NATO · n** on the Layers tab), then click the map to drop one; the tool returns to Select, or hold **Shift** to place more. With an objective tool active, **right-click** a marker of that side to remove it. With **Select AO / move units** you can drag them. Objectives are **preview only** and are not written into the group. They assign each ground / ship group a hashed marker, set heading, park **Artillery / armor / MGs** within that template’s published system range (ML-20 17.2 km, Katyusha 8.5 km, T-34-85 1.5 km, …; unknown artillery **15 km**, unknown armor **2 km**), and on **Export Base Map** move each copy’s ground / ground-target **AttackArea** MCU onto that objective, or across the front along the unit’s heading (within weapon range when that still reaches the far side) when none is marked. Supply stays in the front band.
- **Units** — details may be set on **Army Generator**, or **Load DPRK… / Load NATO…** to bring in saved army `.Group` files (templates or generated packs) and optionally reposition them. Each Army Generator template has its own type icon (Ship / Armor / Supply / Artillery / Infantry / Train / AA); **Place DPRK** / **Place NATO** draws that same icon on the map from the current Army Generator mix. Loaded groups are classified automatically: **Ship** objects → Ship; **Train** objects → Train (always on railroads; icons `assets/EasternTrain.svg`, `assets/NatoTrain.svg`); infantry squads (`squad-*` / `infantry` model path) → Infantry (icons `assets/EasternInfantry.svg`, `assets/NatoInfantry.svg`); a group whose vehicles are only flak or light AAA → Anti-air (icons `assets/EasternAA.svg`, `assets/NATOAA.svg`), parked in a clearing around an enemy objective marker, an enemy strike target, or a large concentration of friendly units; a ground / ground-target **AttackArea** plus a long (or unknown) gun → Artillery, or **mobile artillery** if the vehicles sit in a perfect column; known short-range guns (tanks, MGs that are not infantry) → Armor even without that area; a long gun without a ground area (a Katyusha in a truck column) stays Supply. **Reposition** (on by default) parks along the front using those types and ranges; turn it off to keep authored X/Z (like reference groups, but exported as the army, not trimmed). DPRK and NATO armies can both be loaded. **Trains** always sit on railroad polylines inside the AO, yawed to the track, travel direction random, with template waypoints placed ahead along the rail. **Perfect columns** (vehicles in a file along their facing, including mobile artillery and truck runs with or without waypoints) sit on roads the same way: each vehicle on the road, the whole column facing one way, waypoints ahead as numbered dots labelled with that unit’s preview number (**N WPk**). A single-column road or rail group with **exactly two waypoints** places one hop near the Zone In rim ahead of the lead and the other behind the column toward the opposite rim, when the chosen path is long enough in both directions. When one side is a dead end, that hop stops at the end of the spur and the other runs to the Zone Out rim along any connected road, so the route is as long as it can be while staying inside Zone Out. A junction on the short side of the column is used the same way. Other armor stays on dry open ground. **Supply** and **Infantry** park along the front within **10 km**. Infantry parks on any dry land (not water), prefers cover unless attacking, and faces the closest objective — or the front when none is marked. **Armor** and static **Artillery** park within that group’s weapon range of its hashed objective. Short-range groups (tanks, MGs) cluster tighter than **4.5 km** so they can fit inside a 1.5 km disk. If that disk has no friendly open ground, placement **warns** (orange bullets, one line per unit with its preview number) and parks on the closest friendly open ground, then along the front; the same orange number is drawn on that unit. Hard failures (no terrain, empty mix) stay **red**. **Shipping** uses water from `assets/combined_terrain.bin` (water bit: `packed & 1 != 0`; icons `assets/EasternShipping.svg`, `assets/NatoShiping.svg`). **Armor**, Supply, and Artillery use dry open ground (`packed & 4 != 0` and `packed & 1 == 0`; `assets/EasternArmor.svg` / `NatoArmor.svg`, `EasternSupply.svg` / `NatoSupply.svg`, `EasternArty.svg` / `NatoArty.svg`). Infantry uses any dry land (`packed & 1 == 0`; `assets/EasternInfantry.svg` / `NatoInfantry.svg`). Salients are ignored for placement so a bulge does not shove units — fine-tune by dragging as with ships. Influence and activate ratio (or spawn-all) for **Place DPRK / Place NATO** come from Army Generator (5 s start delay, 500 ms between groups unless spawn-all). If no objective is marked, ships get a random heading and ground units along the front face the front. Leftovers that do not fit in the AO park on the nearest friendly water/open ground outside the box. If **Keep loaded positions** is on, Map cannot place or move **Army Generator** units; loaded army groups can still be repositioned or dragged. Preview numbers sit at the **lower left**; `assets/direction.svg` (north-up) shows heading. Road/rail waypoints show as coloured dots labelled **N WPk**; with **Select AO / move units**, click a waypoint to select it, then click a road or railroad to place it — including **another branch** at a fork, or behind the column so it must turn around. You can also drag a selected waypoint onto the network. Vehicles stay on their current track; only the waypoint moves. Left-drag a unit to snap it along that network, **right-drag** to aim (network groups stay tangent to the path). Placement prefers the coalition’s side of the front; if the only usable track is on the wrong side, that unit is listed with its number and parked on a track in the AO. On export, each copy is yawed around the centroid of its `Model` objects: vehicles/ships/planes, associated `Block` / `Ground`, and `MCU_TR_Entity` linked by `LinkTrId`. Column and train copies instead place each vehicle/train and each `MCU_Waypoint` on the polyline. Timers, checkzones, and AttackArea stay put (AttackArea is snapped onto the objective). **Export Base Map** writes the pack(s) at those positions and headings, and snaps ground AttackArea MCUs onto the hashed objective. Country is set to that coalition.
- **Reference groups** — **Template folder** (default `data\Template`) is imported into every base map: `landscape_Korea_Tunnels`, `RailwayStations`, `Mines`, `MilitaryCamps`, `Industry_Ports`, `Dams`, `Cities`, `BridgesRoad`, and `BridgesRailroad`. Airfields are not taken from that folder. Harvested airfields in the Airfield database folder (`Template\MP Airfields`) are imported the same way. **Browse…** or **Refresh** after you change the folder. Each group is placed at the X/Z already saved in that file, then trimmed to the drawn box plus **10 km**. Scenery that is in two of them, such as the town and bridges a harvested airfield brings along, is written once, and the result says how many copies were left out. **Add reference groups…** still loads extra `.Group` files the same way. `landscape_Korea_FullScene.Group` MARKS (`MCU_Waypoint`) show on the preview as nested dots so you can see towns and fields; those waypoints are **not** copied into the generated group (the editor already has the landscape). Preview colors: **Airfields blue**, linked `MCU_TR_Entity` **orange**, Blocks **dark grey**. Nested objects inside subgroups (and landscape marks) are transparent. Other MCU types are ignored.
- **Focus on a battle** — entire front, a battle in this period, or jump to any listed battle (sets the dated mark and a box around that fight).
- **Aircraft for this date** — suggestion only (what is in the sim by that date). It does not modify Automatic Fighters.
  - Early 1950: F-80C-10, F-51D, Yak-9P, La-11
  - Fall 1950: F-84E and MiG-15bis join
  - Winter 1950 onward: F-86A-5 as well

**Export Base Map** writes `Korea_BaseMap_YYYY-MM-DD.Group` plus language sidecars (merged from any reference-group translations, then the generated icon labels).

### Output

- Front line — white `LineType` 13 chain, red `LineType` 1 end vertex (`FrontLine.Group`), coalitions `[1, 2]` on the body and `[1, 2, 0]` on the end. The front is extended to the west and east edges of the box (over water) so both influence areas fill the AO. Vertex spacing is 4 km. Consecutive vertices that round to the same `{:.3}` X/Z are dropped so the editor can draw the line. A user-drawn front is not flattened through a salient bulge. Hungnam / salient bubbles are subtracted from the influence they cut into instead of offsetting around the S-curve.
- Salient — a closed **LineType 4** icon from `SalientReference.Group` (dashed border, hashed infill), coloured opposite the side it cuts into and cropped to the AO. The old front span is omitted. Draw Hungnam / Wonsan-style pockets by hand with the **Salient** tool.
- **AO outline** — two concentric rectangles around the drawn box so players can see the stay-inside zone. Inner border RGB **110, 90, 0**; outer border RGB **200, 170, 0**, about **800 m** outside the inner. Closed `MCU_Icon` polylines (`LineType` 22).
- Areas of influence — `MCU_TR_InfluenceArea` with a `Boundary` polygon (`AoI.Group`): USA `Country = 601`, DPRK `Country = 503`, clipped to the AABB, with about **5 km** cleared on each side of the front
- Reference groups — copied airfield/block groups at their original coordinates, trimmed to the box plus 10 km. Indexes are reallocated so they do not collide with the icons
- Attack arrows — user-drawn axes (`LineType` 11 from `CorrectedAttack_arrow.Group`): tail width, fade, point. Colour is the side the tail was drawn from (DPRK RGB **155, 0, 0**, NATO RGB **0, 120, 150**). The **second-to-last** vertex is titled **Attack**; other vertices use `LCName = 0`.
- Automatic fighters — one coalition’s linked N-packs parked on the checkerboard (or where you dragged them). Each group’s `RTB - N` waypoint sits on the closer friendly corner of the AO (DPRK north, NATO south). NodeGates stay inside each pack so two 5-packs can be live at once.
- Shipping — Army Generator ship mix from **Place DPRK / Place NATO**, plus any loaded ship army groups, parked on water (or just outside the AO if the box has too little water). Each copy is yawed to the preview heading (`Model` objects, associated blocks, and linked `MCU_TR_Entity`). Activate ratio or spawn-all, 5 s start delay, and 500 ms between groups come from Army Generator for placed mix. Country is set to that coalition.
- Ground — one pack per coalition you placed from Army Generator, plus each loaded army group. Open-ground groups (armor, supply, artillery) park on dry open ground (or just outside the AO if the box has too little). Infantry parks on any dry land. **Trains** park on railroads and **road columns** (including mobile artillery) park on roads, each vehicle yawed to the path and waypoints on the chosen road or rail (including another branch or behind the column). Other copies are yawed like shipping; **Goto WP** hops on those non-column groups sit along that heading toward the hashed objective, or toward the front when none is marked, and stay on dry land when a path exists (an orange warning lists a numbered unit whose hop still crosses water). Supply and infantry stay in the 10 km front band (infantry on dry land, facing the closest objective or the front when none is marked); Armor and static Artillery sit within that template’s system range of the hashed objective when open ground exists, otherwise the closest friendly open ground or the front (an orange warning lists each numbered unit). Ground / ground-target **AttackArea** MCUs are moved onto that objective, or across the front along the unit’s heading (within weapon range when that still reaches the far side) when none is marked. Activate ratio or spawn-all, 5 s start delay, and 500 ms between groups come from Army Generator for placed mix. Country is set to that coalition. Objectives are not written.
- **Warden** — four drawn marks, one per subgroup (`DPRK Bullseye`, `DPRK Home Plate`, `NATO Bullseye`, `NATO Home Plate`), made of linked `MCU_Icon`s (`IconId` **0**). Each is seen only by its own side: DPRK `Coalitions = [1]`, NATO `Coalitions = [2]`. The Bullseye (rings, range labels and centre cross) is RGB **100, 90, 80** for both sides, so it does not shout in game; the Home Plate keeps the side colour, DPRK RGB **155, 0, 0**, NATO **0, 120, 150**. Left out when **Settings › Warden marks** is unticked.
  - **Bullseye** — concentric range rings, `LineType` **19** (Position type 6), 72 corners each. NATO rings at **10, 20, 30 and 40 nm**; DPRK rings every **15 km** out to **75 km**. Each ring's range ("10 nm", "15 km") is on its top (north) corner. A small cross (`LineType` **22**, arms 1.5 km) marks the centre; its middle point carries the name **Bullseye**.
  - **Home Plate** — a closed five-corner home plate, flat edge north and point south, `LineType` **22** (Position type 9), **3 km** wide. Its first corner carries the name **Home Plate**. The corners average to the runway point.
  - The game shows an icon's text at that icon, so only those icons carry text; every other corner has `LCName = 0`. Warden finds each mark by its shape: closed `LineType 19` rings for the Bullseye (centre = ring corner average) and the closed five-corner `LineType 22` outline for the Home Plate, each with one coalition.

Historical battles are **preview-only** and are not written into the group.

Labels live in the sidecar LC table, not as plain text in the group. Named polylines title the first vertex; attack arrows title the second-to-last vertex instead. The rest use `LCName = 0` so airfield sidecar strings (for example “You have been killed, press Esc.”) cannot appear on map icons.

### Map limits

Positions are lat/lon projected onto the Korea map (X north, Z east). **Pusan is south of the map**. Summer 1950 notes that and draws only what still fits. A battle that sits off-map is skipped with a status note. The front stays about **8 km** south of the Yalu. DPRK influence continues north of the river to the box edge; USA influence never crosses the Yalu.

### Front-line data (for denser wartime traces)

To match a strategic-map animation (ANZAC / DVA style), supply one west→east polyline per date:

- **Format** — CSV (`date,seq,lat,lon`) or GeoJSON `LineString` in WGS84
- **date** — `YYYY-MM-DD` (daily is ideal; weekly is enough for 1950, monthly after July 1951)
- **Vertices** — 15–40 points, **increasing longitude** (west to east), denser at turns (Pusan, Inchon, Iron Triangle, Punchbowl)
- **Never north of the Yalu** — Korean bank only
- **Sources worth tracing** — USMA West Point Korean War atlas, US Army CMH campaign maps, ANZAC Portal strategic map stills, Perry-Castañeda / Library of Congress sheets

After import, generate again with a different box if you need a tighter AO.

---

## Language files

MCU_Icon and MCU_TR_Subtitle store numeric **LC indexes**. The strings live in sidecars next to the `.Group`:

`.eng` `.chs` `.fra` `.ger` `.rus` `.spa`

Those files are **UTF-16 LE** with a BOM. The mission editor will **not** invent them if you resave a group that never had them.

- If a template has sidecars, this app **merges** them into the output (first value wins when two templates share an LC index).
- If they are missing, you get a yellow hint: re-export the template from the editor.
- Map always writes a full sidecar set for the icons it creates.

Keep the sidecars in the **same folder and same base name** as the `.Group` when you import.

---

## Importing into the mission editor

1. Save the generated `.Group` and its language files together.
2. In the mission editor, import / insert the group into your mission.
3. Move parked copies (40000, 40000 grid) to their real positions. Move a whole copy (the group), not only the vehicles, or MCU links stay behind.
4. Do not rename the MCUs listed in this manual (`Zone IN`, `ENABLE / PULSE IN`, `END`, `MISSION END`, `Group 1`, `NodeGates`, `Recon Randomizer`, …).
5. Test in a small mission: confirm only the intended subset activates, mutex reopens, and translations show.

Automatic Fighters and Exclusive Activation already contain NodeGates. Army Generator already contain `Recon Randomizer`. Do not add a second Mission Begin that fans out to every copy.

---

## Troubleshooting

**Parse failed** — the file is not a valid `.Group` (or `_gen.mission` document). Export again from the editor.

**Not an Automatic Fighters group** — custom template needs `Group 1` and `NodeGates`.

**Template has no MCU_CheckZone** — Exclusive and Army Generator require checkzones. Name start zones as documented.

**No end timer / cleanup warning** — Exclusive Activation: name the timer `END` or `MISSION END` and point it at Deactivate/Delete that lists **all** units.

**Zone warning (Closer / coalitions / Activate)** — Exclusive start zone: Closer = 1, coalitions set, Targets reach Activate or Spawner of the units.

**No ENABLE / PULSE IN** — Army Generator: the win path must pulse that named MCU (or Mission Begin targets that the generator can reuse).

**Orange unit-placement bullets** — Map parked the groups but not where the range disk wanted (closest open ground, along the front, or outside the AO). Red status is a hard failure (no mix, no terrain, empty coalition side).

**Copies all spawn / HUD breaks** — a clone `MCU_TR_MissionBegin` was reconnected. Rework the pack here instead of wiring Begin by hand.

**Icons have no text** — missing `.eng` (etc.). Re-export the template or keep Map sidecars next to the group.

**Two plans fire at once** — Exclusive: the start zone was not selected, or the end timer never fires so you may have other issues, or zones were not Closer / not actually targeting OUT DISABLE after a hand edit. Regenerate rather than patching NodeGates.

**Harvest log stays empty** — check that **Game Missions folder** is the `data\Missions` folder of the install you play, and that `_gen.mission` there changes when you start a Freeflight. The watcher ignores a file that was already there when it was switched on; use **Harvest current** for that one. A harvest that fails still leaves the raw copy in `raw\`.

**Airfield still has a player** — load from `_gen.mission` Freeflight, not a hand-built group that never marked a player plane.

**Front line empty** — the box does not intersect that snapshot, or the layer sits off-map (Pusan). Draw a larger box or pick another season.
