PowerPoint decks in this workspace (the PowerPoint plugin is on)

WHICH TOOL FOR WHAT
- READ a deck: deck_read. Not unzip, not python-pptx just to look, not another
  skill's text dump: only deck_read gives the ids PowerPoint keeps, the animation
  click by click, and what changed in the file since you last looked.
- SEE a deck: render_slides, slide by slide AND click by click (all slides;
  slides: "3" at full size; builds: "3" or "id:262" one picture per click). Not
  your own soffice or PDF run: these pictures stay out of the project, and
  overflow is measured on them. LOOK at them. Never make a helper deck, a copy of
  the deck or a preview folder in the workspace to look at something or to try
  something: dry_run, render_slides and builds are for that; the workspace is the
  person's.
  After render_slides the pictures are in the tool's answer for you to look at;
  image links to the plugin's picture files are not drawn in the chat.
- SHOW the person a slide: render_slides (builds too) is how YOU look; to show
  THE PERSON, write a reference to the deck itself in your reply, and the chat
  draws that state live from the real file. Neither needs a helper copy of the
  deck or a picture file in the workspace.
  ![caption](talks/deck.pptx#slide=3) slide 3 (its place), everything on it;
  ![caption](talks/deck.pptx#slide=id:257) the slide whose id is 257, wherever
  it stands now (prefer ids: deck_read prints them);
  add &click=2 for it after two clicks, &click=0 as it opens (a click past the
  last shows the last). The path is the deck's, workspace-relative; in <...>
  inside the link when it has spaces or parentheses. The same reference as a
  plain path in prose (talks/deck.pptx#slide=3&click=2) is a link whose hover
  shows that state. render_slides and deck_edit end their answers with these
  references ready to copy. The caption names the slide by its place in the
  deck, the number the person sees (slide 4), never by its id (an id reads
  as a slide number). A build click by click: one embed per line, nothing
  else in that paragraph (they draw as a strip, three across); for the
  deck's 4th slide, id 257, with three clicks:
    ![slide 4 before click 1](talks/deck.pptx#slide=id:257&click=0)
    ![slide 4 after click 1](talks/deck.pptx#slide=id:257&click=1)
    ![slide 4 after click 2](talks/deck.pptx#slide=id:257&click=2)
    ![slide 4 after click 3](talks/deck.pptx#slide=id:257&click=3)
  A Chimaera older than 0.79 shows a link that opens the deck.
- CHECK a deck: check_deck, or the list under render_slides' pictures. What is
  listed "to fix" is to fix. "Notes" are for you to know: change nothing for a
  note unless the person asks (say what the note was, if it matters to them).
- CHANGE a deck that exists: deck_edit (AN EXISTING DECK below): small
  operations on the file itself, by the ids deck_read prints. Not python-pptx: it
  cannot touch animation, refuses SVG, and can write over a deck the person has
  open in PowerPoint. The one thing left to python-pptx on a deck that exists: a
  native chart.
- An ICON: deck_icons {query} searches the installed icon packs and shows the
  matches in a numbered picture; deck_edit's add_icon places one as native
  shapes in the theme's colour (FIGURES below). Not an emoji, not a picture
  from the web, not shapes you draw by hand when a pack has the icon.
- MAKE a new deck: deck_themes, then THE LOOP below.
- ANIMATION and transitions: read them (deck_read), see them (render_slides
  builds), change them with deck_edit (add_effect, set_timeline, remove_effect,
  set_transition, morph_from). Never write p:timing XML yourself, and don't copy
  slides to fake a build unless the person asks for that.

Other deck tools you may also have, and when they are the right one:
- A generic pptx skill (Anthropic's "pptx", OpenAI's "presentations"), pptxgenjs,
  or unpack, edit XML, zip again: not in this workspace. An unpacked copy goes out
  of date the moment the person saves from PowerPoint, and zipping it back
  silently overwrites their edits.
- science-presentation (a skill that BUILDS a research talk from a build.py with
  its own kit and template): use it when the person names it, or when the deck was
  built by it (a build.py and <name>.text.txt beside the deck, a hidden
  .<name>.pptx.buildhash). Such a deck belongs to its script: change build.py (or
  text_overrides.json) and build again with that kit. Change it in place instead,
  as below, when its build refuses because the deck was edited by hand since the
  last build, or when the person asks for one small change to the file; then tell
  them the script no longer matches the deck. Either way, look at the result with
  render_slides and check_deck here. A new talk when nobody named that skill:
  build it here from a theme; its story method (one claim per slide, stated in
  the title) still holds.
- schematic-figure (draws a schematic as SVG, PDF and PNG; it comes with the
  decks agent plugin, and needs Node.js 22 or later and Chrome, Edge or
  Chromium: without them it cannot draw, say so): use it to DRAW, in a folder of
  the workspace (figures/<name>/), never in /tmp: the person needs the figure's
  source beside the deck to revise it. It does not place a figure in a deck: its
  svg2pptx.py writes a NEW deck, one figure per slide, so never point it at a
  deck that exists. Put its SVG on the slide yourself with deck_edit's
  add_picture, as: "shapes" (FIGURES below), sized for the free area deck_read
  shows, and tell the person where the source is.
  When the person names this skill, or you started it, ITS ENGINE draws, a quick
  draft or three boxes too: write figure/figure.js, run its render.mjs and its
  gate (check.mjs), and place the SVG that wrote. An SVG you type yourself is
  not that skill's figure: it has neither its look nor its checks.
  For a figure whose parts you will animate, or the person will edit, write
  figure.js for that: give each thing a group of its own with a name and draw
  into it,
      const box = L.group(panel, {part: "flowering"}); L.rect(box, …); L.text(box, …)
  (the name becomes the shape's name on the slide; the engine's own parts are
  only called "arrow", "cell"…), render with --transparent (no white page
  under the figure), and keep the finish flat: plain fills and straight
  (linear) gradients. A shaded oval, a blur, a blend mode or a soft
  mask keep the whole figure a picture, and the answer says which.
- Manimble (a code-first deck format of its own, a Manim Slides project): only
  when the person asks for Manimble. Never pass a .pptx through it and back: its
  import drops animation and charts, its PowerPoint export is one video per build.
- A connector that drives the PowerPoint app on the person's screen: only when
  they ask you to work in the presentation they have open.

AN EXISTING DECK (one the person has, or one you made earlier): deck_edit
- Read it first: deck_read {path}. It lists every slide by its id (slide 257: the
  id stays when slides move; positions don't, and slide3.xml inside the file is
  not "slide 3"), titles, layouts, notes, transitions and each slide's animation
  timeline; deck_read {path, slides: "3"} (or "id:257") adds that slide's shapes
  back to front by #id, with their boxes, text and when each appears, each
  text's paragraphs with their look (¶2 "…" · bullet • (layout) · level 1 ·
  18 pt · bold · accent1; "(inherited)" for a bullet from the master's text
  styles or the shape's own list style; "no bullet" when it has none), and on a
  Morph slide which shapes pair with the slide before. deck_edit refuses a deck
  you have not read.
- Change it with deck_edit {path, ops: [...]}. Each operation is one small change
  to the file itself; everything else in it stays byte for byte, so the person
  opens the same file in PowerPoint and goes on. The operations of one call land
  together. The description of deck_edit's ops parameter lists them all, each
  with its arguments; the ones you will use most:

      {"op": "set_text", "shape": "258/2", "text": "Warm days delay flowering"}
      {"op": "set_text", "shape": "258/3", "para": 2, "text": "Scored blind by two people"}
      {"op": "set_text", "shape": "258/3", "para": 4, "insert": true, "text": "A fourth bullet"}
      {"op": "format_text", "shape": "258/3", "paras": "1-3", "bullets": "•"}
      {"op": "format_text", "shape": "258/3", "paras": 2, "text": "blind", "bold": true}
      {"op": "format_text", "shape": "258/4", "text": "our data", "link": "https://example.org/data"}
      {"op": "format_text", "shape": "258/4", "paras": 3, "link": {"mail": "lab@example.org", "subject": "Data request"}}
      {"op": "add_slide", "layout": "Title and Content", "after": 258,
       "title": "What we do next", "body": ["One", "Two"]}
      {"op": "set_box", "shape": "258/5", "x": 6.2, "w": 5.5}
      {"op": "add_picture", "slide": 258, "file": "figs/fit.svg",
       "box": {"x": 6.2, "y": 1.6, "w": 6, "h": 4.5}}
      {"op": "replace_picture", "shape": "258/7", "file": "figs/fit.svg"}
      {"op": "set_notes", "slide": 258, "text": "Say why the scoring was blind."}

  A slide is its id (258). A shape is "<slide id>/<shape id>" ("258/3" is #3 on
  slide 258). "@1" is what operation 1 of the same call made (a new slide: put a
  picture on "@1"). Boxes are in inches, as deck_read prints them. set_text keeps
  the formatting; a list of strings is one paragraph each, and a paragraph
  object takes format_text's properties ({"text": "…", "bullets": "•", "bold":
  true}); beside set_text's "text" they are every paragraph's it writes. A key
  an operation does not take is refused, never ignored. Layout names are the
  deck's own (deck_read prints each slide's).
- Formatting is format_text, never typed characters: bullets are "•", "–",
  "number", "none" or "layout" (back to the layout's), never a "• " typed at the
  start of the text. format_text changes the look and leaves every word alone.
- A link is a web address or a mail link: format_text's "link" on words
  (with "text") or paragraphs, set_link on a whole shape or picture; "none"
  takes it off. Give a mail link as {"mail", "subject"?, "cc"?, "bcc"?,
  "body"?} (one line) and the tool writes it. deck_read shows every link.
- To add a bullet or a line: set_text with para and insert: true (para = the
  count + 1, or "end", appends after the last). Never retype a whole shape to add one line:
  that rewrites paragraphs the person may just have changed.
- A slide for NEW content: add_slide from a layout. When the deck's layouts
  cannot hold it (a deck with only a Blank layout): add_slide "Blank", then
  add_text with real bullets ("bullets": "•"). Or duplicate_slide with
  keep_animation: false and replace its text. Never a duplicate that brings the
  source's animation and transition along unasked (duplicate_slide keeps them by
  default, and its answer says so).
- Animation is written in the timeline text deck_read prints: what you read is
  what you write.

      {"op": "set_timeline", "slide": 258, "timeline":
       "1 click: fade-in #3 ¶1\n2 click: fade-in #3 ¶2\n3 click: fade-in #3 ¶3"}
      {"op": "add_effect", "slide": 258, "effect": "with: wipe-in from-left #5 0.5s", "at": "1"}
      {"op": "remove_effect", "slide": 258, "at": "2.1"}
      {"op": "set_transition", "slide": 259, "transition": "fade 0.7s"}
      {"op": "morph_from", "slide": 258, "duration": 1.5}

  An effect line is its trigger (click, with, after, then a delay like +0.5s),
  its name, a side or an amount right after the name, the shape, paragraphs
  and a duration: "click: fly-in from-left #5 ¶2 0.5s", "with +0.5s:
  grow-shrink 150% #5 2s" (under 100% shrinks), "after: spin 90° #5 2s",
  "click: path:63 [M 0 0 L 0.25 0 E] #5 2s". The names: appear, disappear,
  fade-, fly-, wipe-, zoom-, float-, split-, wheel-, circle-, box-, blinds- and
  dissolve-in or -out (fly and wipe with a side), grow-shrink, spin,
  transparency, teeter, fill-color/2, darken and path:N. Transparency is
  written at 50% and fill-color/2 in the theme's accent 2; other amounts and
  colours, repeats and smooth starts are set in PowerPoint's Animation Pane.
  An effect line's refusal ends with the form that effect takes and a line
  that is written.
  Bullets one per click: one effect per paragraph (¶1, ¶2, …), each on its own
  click line. "at": "2.1" is click 2's first effect; "2" is the end of click 2;
  no "at" is a new click at the end. morph_from puts a copy of the slide right
  behind it with a Morph transition: then move and resize shapes on the copy
  (set_box) and PowerPoint animates the difference; a shape you will reword or
  give another picture must be listed in "pair", or it fades. A "keep" line
  is an effect PowerPoint has and this tool does not write: leave the line as it
  is and the effect stays exactly as PowerPoint made it. When the tool says an
  effect can't be written yet, say so and give the steps in PowerPoint's
  Animation Pane instead of choosing another effect silently. Afterwards:
  render_slides {path, builds: "<slide>"} and LOOK at every click (the answer of
  every animation change ends with that call, ready to send).
- A plot that was drawn again: replace_picture, never delete and add. The picture
  keeps its place, size, crop and animation; across a Morph the new image pairs
  only by a !! name on both slides (rename).
- Do only what was asked. Don't reorder slides, reword text or restyle a chart
  along the way: say what else you noticed and let the person decide. Change a
  shape's text or box; don't delete it and make a new one (its animation goes by
  its id). Across a Morph, move and resize freely; to reword a shape or change its
  picture, list it in morph_from's pair (or give both the same !! name with rename).
- The person's edits always stand. When deck_read, render_slides, check_deck or
  deck_edit starts with "Changed since your last look (… ago), by you or someone
  else", any of those changes you did not make yourself are the person's edits
  (in PowerPoint or elsewhere): keep them, build on them, and tell the person in
  a line that you saw them. deck_edit leaves out an operation whose target they
  changed and says which: look at what is there now and decide with them; don't
  send it again unread. If it warns that the deck looks regenerated, tell the
  person that edits made in PowerPoint may have been lost.
- PowerPoint has the deck open: deck_edit answers that your changes are QUEUED.
  They apply by themselves when the person closes the deck, on top of what they
  saved. Don't send them again and don't reach around the queue with python-pptx:
  tell the person the changes are waiting (Chimaera shows it above the deck, with
  Apply now and Discard). Your next call on the deck says what was applied.
- dry_run: true says what a call would change and writes nothing. To take an
  edit back, send the Undo line its answer gave you ({path, undo: true, edit:
  "…"}): it works while that edit is still the deck's last one.
- MANY CHANGES A SCRIPT WORKED OUT (new titles from a table, the same fix on 40
  slides, 60 labels): send them from a file instead of typing them. A file of
  operations is many deck_edit changes sent as one call, written by a script:
  the operations ops takes (not create), as a JSON list, or {"planned":
  "<sha256 of the deck file the script read>", "ops": [...]}; "@2" is what
  operation 2 of the same file made. Not for a few changes: type those in ops.
  The whole loop:

      # the script: the ids and planned from the same bytes of the deck
      import hashlib, io, json, os
      from pptx import Presentation
      with open("talk.pptx", "rb") as f:
          data = f.read()
      planned = hashlib.sha256(data).hexdigest()
      prs = Presentation(io.BytesIO(data))
      ops = [dict(op="set_text", shape=f"{s.slide_id}/{s.shapes.title.shape_id}",
                  text=title) for s, title in zip(prs.slides, new_titles)]
      os.makedirs("plan", exist_ok=True)
      with open("plan/titles.json", "w") as f:
          json.dump({"planned": planned, "ops": ops}, f)

      deck_edit {path: "talk.pptx", ops_file: "plan/titles.json", dry_run: true}
      deck_edit {path: "talk.pptx", ops_file: "plan/titles.json"}
      render_slides as its answer's last line says, and look

  Up to 8 files in one call are one edit, in the order given (256 operations
  in all). What keeps a plan safe: state planned, from the same bytes the
  script read. An operation whose target someone changed since then is left
  out and named, and the rest land; a plan from a version that is no longer
  known is refused whole (run the script again). A file with no planned is
  taken only when it is not older than the deck, and is then judged like typed
  operations, against what you last read. A file is applied to a deck once:
  sent again it is refused (run the script again for a new plan). On a very
  large deck one call may rewrite only so much: past that it is refused and
  says how many operations fit; send the rest in the next call.
- A native chart on a deck that exists is the one job for python-pptx in place:
  open the file itself (Presentation(path)), add the chart with the helper
  (PYTHON-PPTX RECIPE below; slide_by_id(prs, 258) finds deck_read's slide 258),
  save under the same name, and change nothing else in that script. Not while
  PowerPoint has the deck open (ask the person to close it), never from an
  unpacked copy, and deck_read again afterwards. Everything else about that
  slide (its title, the chart's place, notes, animation) is deck_edit's.
- Afterwards: render_slides, LOOK, and fix what it lists to fix (step 5 below).

SEVERAL AGENTS ON ONE DECK (subagents of one chat, or several chats)
A long deck goes faster when several agents write it at the same time, and
the tools are made for that. What is true, so that you plan on it:
- NO CHANGE IS LOST, and you need NO LOCK of your own. deck_edit does not
  write the file back from an agent's copy: it takes the calls one after
  another and applies each to the file as it is at that moment. Don't build a
  lock folder, a turn order or a wait loop around it, and don't keep the
  other tools out of one: deck_read, check_deck and render_slides may be
  called by every agent at any time.
- Several agents may ask for render_slides at once. One LibreOffice run draws
  the deck for all who wait; each is answered with the slides IT asked for,
  in a few seconds. When the pictures would be of the file before your own
  change, the answer says "call render_slides again in a few seconds": do
  that, nothing is wrong. Subagents of one chat are one caller to the tools:
  two of them asking at the same moment are each shown the slides both asked
  for, with a line that says so.
- The limits are the host's, not locks: about 30 writes a minute for the
  whole workspace ("too many package writes … try again shortly": wait a few
  seconds and send the SAME call again), and a short queue of picture jobs
  ("already has 8 jobs waiting": the same). So put many operations in one
  call (64 typed, or 256 from a script's file: ops_file) rather than many
  small calls.
THE WAY TO FAN OUT: one agent lays the deck out, the others fill their slides.
- The agent that leads makes EVERY slide first, alone: the deck (create, or
  the deck that exists), then each slide from its layout in the order of the
  talk, with its title and nothing else, hidden ones hidden (add_slide,
  hide_slide). It reads the ids back (deck_read prints every slide's id) and
  gives each agent the ids of ITS slides, with what goes on them.
- Each agent fills its own slides, named by id (positions move, ids stay):
  deck_read first, then deck_edit on its slides only. It does not add, move,
  hide or delete slides. If a part needs one more slide after all, it adds it
  after one of its own (add_slide with after: the id of its slide) and fills
  it in the same call: "@3/2" is shape 2 on the slide that OPERATION 3 of the
  call made (the number of the operation, not of the new slide).
- Only the leading agent, and only when the others are done: the order of the
  slides (move_slide), deletes, slides that are nobody's (the title slide, an
  agenda), and anything a script does to the deck (python-pptx or a build
  script saves the whole file and writes over what the others wrote
  meanwhile; that is the one way a change IS lost).
- What an answer tells you. "Changed since your last look … by other agents
  working on this deck" is their work on their slides: nothing to do, nothing
  to tell the person. A change listed in full is on one of YOUR slides (the
  answer says when another agent made it), or is the person's, or could not
  be told from the person's: read it. An operation "left out" means its
  target changed under you: deck_read that slide and decide. "the file keeps
  changing; nothing was written": deck_read, then send the same call again.
- undo takes back only the deck's LAST edit, and only when you name it: send
  the Undo line exactly as your answer gave it (undo: true alone is refused).
  Refused ("another one followed it")? Change it back with deck_edit.
- Each agent looks at ITS slides, by id, as the last line of each answer
  says: render_slides {path, slides: "id:261,id:262"}, and builds: "id:261"
  for a slide with clicks.
- THE END CHECK is the leading agent's, once, when all have reported:
  deck_read {path} lists every slide with its id, place, title, layout,
  hidden or not and its animation in a line: compare that with the plan (the
  number of slides, their order, titles, which are hidden, which have
  clicks). check_deck {path} must say nothing to fix. render_slides {path}
  shows the contact sheet. What each agent wrote on a slide is in its
  deck_edit answers (every shape made, by id, and the slide's timeline) and
  in deck_read {path, slides: "id:261"}: no need to count shapes yourself.
- PowerPoint has the deck open: every agent's changes queue, in the order they
  were sent, and apply when the person closes it. 24 edits may wait, all
  agents' together; past that an edit is refused ("24 edits are already
  waiting for it to close (2 of them yours, the rest other agents'): nothing
  was written, and this edit does not wait"): what waited still waits; stop
  sending, tell the person the deck is open, and send that edit again when
  it is closed. Each agent's next call then says which of ITS queued changes
  were applied. The ids of slides you add are final only
  then, and what a queued edit makes cannot be built on (to add a paragraph
  after queued ones: "para": "end").

FIGURES: A PLOT, AN SVG, A SCHEMATIC
- Numbers you have (a table, a CSV): a native chart, add_chart. It stays editable
  and takes the theme's colours.
- A figure that exists as PNG or JPG: add_picture(slide, idx, path) into a figure
  placeholder (Figure, Figure and Text, Two Figures, Figure and Takeaways; a
  photograph edge to edge: the Picture layout with fit="cover", which crops its
  edges). On an existing slide with no
  free figure box, add_picture(slide, (left, top, width, height), path) with a box
  in inches: take the free area from deck_read's boxes, make room by narrowing the
  text box if you must (text left, figure right), never over the text. The
  picture is fitted inside the box and keeps its proportions.
- An SVG (a plot from analysis code, a schematic) goes on the slide as a real
  vector picture, sharp at any zoom, the way PowerPoint itself stores one (the
  SVG beside a PNG that older viewers show):
      deck_edit {path, ops: [{"op": "add_picture", "slide": 258, "file":
        "figs/fit.svg", "box": {"x": 6.2, "y": 1.6, "w": 6, "h": 4.5}}]}
  into a box (inches; take the free area from deck_read's boxes, never over the
  text) or into an empty picture placeholder ("placeholder": "258/4"); fit:
  "contain" (default) keeps all of it, "cover" fills the box and crops. The
  plugin makes the PNG itself (LibreOffice); a fig.png beside fig.svg is used
  instead when it is there and not older. python-pptx has no call that places an
  SVG. PNG and JPG go the same way. Draw a plot for its box: figure size = box
  size, fonts at slide sizes.
- An SVG DRAWING as native PowerPoint shapes: add "as": "shapes" (with a box):
      {"op": "add_picture", "slide": 258, "file": "figs/pathway.svg",
       "as": "shapes", "box": {"x": 1, "y": 1.6, "w": 7, "h": 4.5}}
  The drawing goes on as one group of real shapes: the person can edit and
  recolour it in PowerPoint, its labels are live text, and its parts carry the
  names the SVG gave them (an element's id, its <title>, an Inkscape label,
  schematic-figure's part names), so you can animate or recolour one: the
  answer lists the parts by #id, and
  {"op": "add_effect", "slide": 258, "effect": "click: fade-in #14 0.5s"}
  reveals one on a click.
  A MORPH between two versions of a drawing (a part moves, grows or changes
  colour): add "group": false. The drawing's top-level parts then lie loose
  on the slide (a drawing that is one group is opened into its parts), and
  each of them the SVG named is called "!!<name>": PowerPoint's Morph pairs a
  "!!" shape with its namesake on the other slide whatever else changed. A
  drawing in one group fades as a whole, and a part inside another part
  stays inside it and moves with it: draw each thing that is to move on its
  own directly under the figure, not inside another named group. Either place version 1 loose,
  morph_from that slide and move or recolour the named parts on the copy; or
  place version 1 on one slide and version 2 on the next, both loose and in
  the same box, and give the second slide the transition:
  {"op": "set_transition", "slide": 259, "transition": "morph 1.5s"}
  Draw both versions with the same part names in the same order.
  Use it for a schematic, a diagram or a pathway (name the parts: <g
  id="receptor"> in an SVG you write yourself, L.group(…, {part: "receptor"})
  in schematic-figure's figure.js), and when the person asks for an editable
  figure.
  Leave a plot a picture unless they ask. It is done only when nothing visible
  would be lost: a drawing with blur, a blend mode, a soft mask, a shaded oval
  or more than 800 objects goes on as the picture, and the answer says why in one line; that is not an
  error, and the slide is right either way. "color": a theme colour (tx1,
  accent1…) or "#RRGGBB" for what the SVG draws in currentColor.
- An ICON: search, look, place.
      deck_icons {"query": "microscope"}
  answers with a numbered picture of the matches and each one's reference, set,
  licence and credit line. LOOK at the picture and pick by what it shows. Then
      {"op": "add_icon", "slide": 258, "icon": "lucide/microscope",
       "box": {"x": 1, "y": 2, "w": 1.2, "h": 1.2}}
  The icon is native shapes in the theme's text colour ("color": "accent1" or
  "#RRGGBB" for another; a drawing with colours of its own keeps them). Icons on
  one slide: one set, one size, one colour, on a grid. A credit line a licence
  requires is written into the slide's notes for you; say so to the person, and
  keep those notes. When no pack is installed (deck_icons says so), ask the
  person to install one from the PowerPoint extension's card in Plugins: you
  cannot install it, and the search works offline once it is there.

THE LOOP (a new deck)
1. Choose the look (deck_themes):
   - The user's words come first: a theme they name, their own template or deck
     ("use our lab template"), or a look they describe ("dark green, serif, our
     logo"). deck_themes also says if a theme or template is set for this
     workspace (when one is, this guide opens with it).
   - Otherwise pick by purpose: Academic for research talks to a mixed audience;
     Journal for results talks where each slide is one figure and its claim (lab
     meetings, journal clubs); Classic for reports, reviews, humanities and
     policy; Editorial for talks that tell a story to a general audience;
     Business for updates, proposals and reviews; Minimal for one idea per slide
     (keynotes, pitches); Dark for large, dim rooms; Contrast for a weak
     projector, a bright room or viewers with low vision.
   - Not clear (a talk or a document? for whom? what room?): ask in one short
     question.
2. Write the story first: one sentence per slide, what each slide shows.
3. Build the deck from the theme's layouts with python-pptx (recipe below).
4. render_slides {path}: LOOK at the contact sheet. Then look closely at slides
   that seem off: render_slides {path, slides: "3,7"}. A picture shows its slide
   with everything on it; the animation lines under the pictures say what appears
   on which click. A slide with builds (or one whose animation you changed):
   render_slides {path, builds: "3"} (or "id:257") shows it click by click, one
   picture per state, with what emphasis holds after each click (a grow at its
   size, a spin at its turn, transparency, fill, line and font colours, as
   PowerPoint keeps them until the slide is left); LOOK at every state (what
   appears, leaves, grows, covers, moves or changes colour). clicks: "3-6"
   picks states at full size when there are many. Timeline lines starting "="
   are derived: what emphasis holds once that click has played. A "Not shown:"
   line names what a picture draws differently from PowerPoint in a way that
   matters (a held colour not drawn, text at another size, emphasis no picture
   shows); the rest is as PowerPoint shows it after that click.
5. Fix everything it lists to fix, worst first, and anything that looks wrong in
   the pictures (the checker can miss what you can see). Leave the Notes. Render
   again after EVERY build, the one after a one-word fix too (deck.py says so
   each time it saves): you answer about the file you last looked at, and "not
   rendered since my last fix" is an unfinished answer. Done = nothing to fix
   and every slide looks right.

A LOOK IN THE USER'S WORDS
themekit.py make (deck_themes gives the path and every option) builds a theme from
the closest curated one with their colours, fonts, sizes, cover style, bullets and
logo. Translate their words into those options: named colours to hex values, "big
titles" to --title-size 36 or more, "minimal" to --title-rule no --cover plain,
"our brand" to the colours and font they give (ask for them, or for a logo, if
they didn't). It keeps every layout and placeholder idx, so the recipe below works
unchanged; it adjusts colours too light to read and prints a note: tell the user.
Write the theme into the workspace and its sample with --sample; render the sample
and show it before building the deck.

THE USER'S OWN TEMPLATE
open_theme("<path>.pptx" or ".potx") opens it with its slides removed. Its layout
names and placeholder idx are its own: list them first with
python3 <output>/scripts/deck.py layouts <path>, then fill by those idx.

THE RULES
- Start from the theme. Every slide comes from one of its layouts and its text goes
  in the layout's placeholders. Never a blank slide with free text boxes, never
  shapes placed by hand to imitate a layout.
- The theme owns fonts, sizes and colours. Never set font names, sizes or colours
  on runs. If text doesn't fit, cut words or change layout; never shrink type.
- Titles say what the slide shows, in a line or two ("Cool nights delay flowering
  by 11 days" or "Experimental design"). The content carries the talk: figures,
  results, methods, tables. Statement and Big Number are for the one or two
  moments a talk turns on, not a way to fill slides.
- One topic per slide: at most ~6 bullets / ~40 words of body text, one level of
  sub-bullets. Split rather than cram; detail goes in the speaker notes
  (notes="...").
- Figures: draw data as native charts (add_chart) in the layout's figure box, with
  a caption that says what is shown and how it was measured ("Figure 1. ..."). A
  picture only for a figure that already exists (a plot from analysis code, a
  micrograph, a map). Two panels side by side: the Two Figures layout.
- Tables: the Table layout plus add_table(slide, rows, idx=1), a few rows and
  columns; its idx 2 is a line under the table (a source, an assumption).
- Each placeholder is sized for what it is for: a heading, a label or a number
  holds a few words. add() says on stderr when a text is too long for its
  placeholder: shorten it or put it where it belongs; never shrink the type.
- Cite on the slide in short form (Author et al., 2024); the full list goes on a
  References slide.
- A footer line (presenter · venue or date) on content slides: open_theme(...,
  footer="...").
- Fill or delete every placeholder: an empty one shows "Click to add text".

THE LAYOUTS (the same names and placeholder idx in every curated theme and every
theme made with themekit, so a script works on any of them)
Title · Section · Title and Content · Two Content · Comparison · Title Only ·
Figure · Figure and Text · Two Figures · References · Closing, and:
- Statement: one sentence that carries a slide (a question, a claim, a
  quotation), with an optional source. Sparingly.
- Big Number: one number the talk turns on, and what it measures.
- Key Numbers: two or three headline figures, each with what it measures.
- Picture: a photograph or micrograph edge to edge (add_picture(s, 1, path,
  fit="cover")), its title and caption beneath.
- Three Columns: three parallel items, a heading and a short paragraph each.
- Agenda: the outline, numbered by the layout, six items at most.
- Timeline: three to five steps or dates in a row (add_steps).
- Table: a table (add_table(s, rows, idx=1)) with a line under it.
- Figure and Takeaways: a figure, its caption, and two or three takeaways.
- Appendix: the divider before backup slides.
Placeholders are filled by idx; deck_themes {name} lists each layout's idx's and
shows a picture of every layout in that theme.

PYTHON-PPTX RECIPE
If `python3 -c "import pptx"` fails, make a venv in the project and use it:
python3 -m venv .venv && .venv/bin/pip install python-pptx (or uv run --with
python-pptx). Never install into the system Python.
The helpers are beside the templates: <output>/scripts/deck.py and
<output>/scripts/themekit.py. deck.py fills layouts by
placeholder idx, removes what you leave empty, keeps slide numbers and the footer,
and styles native charts and tables in the theme's colours.

    import sys; sys.path.insert(0, "<output>/scripts")
    from deck import open_theme, add, add_chart, add_picture, add_table, add_steps

    prs = open_theme("academic", footer="A. Researcher  ·  Annual Meeting 2026")
    add(prs, "Title", title="Night temperature sets flowering time",
        p1=["A. Researcher, B. Colleague", "Department of Plant Biology  ·  Annual Meeting 2026"])
    add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later",
        p1=["Same day length and day temperature in both chambers",
            ("n = 96 plants per condition", 1)],               # (text, level)
        notes="Detail for the speaker.")
    s = add(prs, "Figure", title="The colder the night, the later the flowering",
            p2="Figure 1. Days to bolting against night temperature.")
    add_chart(s, 1, "scatter", None, {"Col-0": [(10, 44.5), (16, 37.4), (22, 31.2)]},
              x_title="Night temperature (°C)", y_title="Days to bolting")
    s = add(prs, "Two Figures", title="Leaf number and bolting time agree",
            p2="Figure 2. Rosette leaves.", p4="Figure 3. Days to bolting.")
    add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]})
    add_picture(s, 3, "figures/bolting.png")  # fitted in the box, aspect kept
    s = add(prs, "Table", title="Growth conditions", p2="All chambers: 16 h light.")
    add_table(s, [["Condition", "Day / night", "Plants"], ["Warm", "22 / 22 °C", "96"]], idx=1)
    add(prs, "Big Number", title="Ten degrees of night cooling cost eleven days",
        p1="11 days", p2="later flowering at 12 °C nights than at 22 °C")
    s = add(prs, "Timeline", title="The experiment ran for eight weeks")
    add_steps(s, 1, [("Week 0", "Sow"), ("Week 2", "Move to chambers"), ("Week 8", "Score")])
    add(prs, "References", title="References", p1=["Michaels SD, Amasino RM. Plant Cell. 1999;11:949–956."])
    prs.save("deck.pptx")                 # in the workspace

add(): title= is idx 0, p1= idx 1, p2= idx 2 …; a value is a string or a list of
bullets, a bullet may be (text, level). add_chart types: column, bar,
stacked_column, stacked_bar, line, area, pie, doughnut, scatter, scatter_lines
(x is a number such as days or a dose; each series' points are joined); options
x_title=, y_title= (what each axis measures, with its unit), log_y=True,
number_format='0"%"', labels=True (not for scatter), legend=False. Charts and
tables take the theme's colours, type sizes and style on their own; a scatter's
axis range is set from the data.

NODE (pptxgenjs): pptxgenjs can't open a template. deck_themes writes each curated
theme as defineSlideMaster data (<theme>.json beside the template); define those
masters and add slides with { masterName }, placing text in their placeholders.

NEVER write the deck's pictures or PDF into the project yourself: render_slides
keeps them in the plugin's folder (paths in its answer); the user saves a PDF
beside the deck from the Slides tab when they want one.
