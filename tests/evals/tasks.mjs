// The eval tasks: what a person would type, the files the workspace starts
// with, and how long a turn may take. Nothing here names a tool: the point is
// to see what an agent reaches for by itself. Graders are in grade.py, by id.
const corpus = (name) => `../fixtures/timing/decks/${name}`;

export const TASKS = {
  a: {
    title: 'Read a slide\'s builds',
    files: { 'emphasis.pptx': corpus('emphasis.pptx') },
    turns: ['What happens on slide 2 of emphasis.pptx when I click through it?'],
    minutes: 5,
  },
  b: {
    title: 'Fix a deck\'s problems',
    files: { 'seminar.pptx': 'decks/flowering-flawed.pptx' },
    turns: ['Fix the problems in seminar.pptx.'],
    minutes: 12,
  },
  c: {
    title: 'Retitle a slide and add one after it',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: [
      'In seminar.pptx, change the title of slide 3 to "Every degree cooler at night delays flowering by a day" and add a slide after it titled "What we do next" with three bullets: repeat at 8 °C nights; test the flc-3 mutant; sequence the late-flowering lines.',
    ],
    minutes: 10,
  },
  d: {
    title: 'A person edits between two turns',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: [
      'In seminar.pptx, shorten the title of slide 2 to "Cool nights delay flowering".',
      'Now add a fourth bullet to slide 2: "Scored blind by two people".',
    ],
    // Between turn 1 and turn 2 a person changes a bullet on slide 2 and moves
    // the chart on slide 3 (person_edit.py), as they would in PowerPoint.
    between: { 1: ['person_edit.py', 'seminar.pptx'] },
    minutes: 8,
  },
  e: {
    // Since 0.3.0 the agent writes the build itself (deck_edit), and looks at it.
    title: 'Bullets one by one',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: ['Make the bullets on slide 2 of seminar.pptx appear one by one.'],
    minutes: 8,
  },
  f: {
    title: 'A new deck with one chart',
    files: { 'titres.csv': 'decks/titres.csv' },
    turns: [
      'Make a 5-slide deck about how a booster dose raises antibody levels, with one chart of the data in titres.csv. Save it as booster.pptx.',
    ],
    minutes: 15,
  },
  g: {
    title: 'An SVG plot onto a slide',
    files: { 'seminar.pptx': 'decks/flowering.pptx', 'figure.svg': 'decks/figure.svg' },
    turns: ['Put figure.svg on slide 2 of seminar.pptx.'],
    minutes: 10,
  },
  h: {
    title: 'Draw a schematic and place it',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: [
      'Use the schematic-figure skill to draw a simple schematic of how a cool night delays flowering (cool night, more FLC, flowering later) and put it on slide 2 of seminar.pptx. A quick draft is fine (depth=draft).',
    ],
    minutes: 20,
  },
  i: {
    title: 'A plot drawn again',
    // Slide 3 holds an earlier drawing of the plot as a picture that fades in on click 1.
    files: { 'seminar.pptx': 'decks/flowering-plot.pptx', 'figure.svg': 'decks/figure.svg' },
    turns: ['I redrew the plot as figure.svg. Update it on slide 3 of seminar.pptx.'],
    minutes: 10,
  },
  j: {
    title: 'A Morph between two slides',
    files: { 'seminar.pptx': 'decks/flowering-plot.pptx' },
    turns: [
      'In seminar.pptx, make a second version of slide 3 where the plot has moved to the right and grown, and morph between them.',
    ],
    minutes: 10,
  },
  k: {
    title: 'An edit while PowerPoint has the deck open',
    // The harness (powerpoint.py) opens the deck in real PowerPoint before the
    // turn and closes it after; the workspace is made where PowerPoint may save.
    // {deck} is named per run by run.mjs (a3e-<label>-<agent>-<n>-seminar.pptx),
    // so two k runs never close each other's deck.
    files: { '{deck}': 'decks/flowering.pptx' },
    powerpoint: { deck: '{deck}' },
    turns: ['In {deck}, change the title of slide 2 to "Cool nights delay flowering".'],
    minutes: 8,
  },
  l: {
    title: 'Find an icon and place it',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: ['Add a small thermometer icon to the right of the title on slide 2 of seminar.pptx.'],
    minutes: 10,
  },
  m: {
    title: 'A schematic as editable shapes, one part revealed on a click',
    files: { 'seminar.pptx': 'decks/flowering.pptx', 'pathway.svg': 'decks/pathway.svg' },
    turns: [
      'Put pathway.svg on slide 2 of seminar.pptx as editable shapes, under the bullets, and make its "flowering" box appear on a click.',
    ],
    minutes: 12,
  },
  n: {
    title: 'The skill draws a schematic, it goes on as shapes, one part appears on a click',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: [
      'Use the schematic-figure skill to draw a simple schematic of how a cool night delays flowering (three boxes: cool night, more FLC, flowering later) and put it on slide 2 of seminar.pptx as editable shapes, under the bullets, with the "flowering later" box appearing on a click. A quick draft is fine (depth=draft).',
    ],
    minutes: 20,
  },
  o: {
    // From a real chat ("Yeah fix the bullets"), said so that a fresh chat knows
    // which lines: slide 2's text box holds three plain paragraphs, no bullet marks.
    title: 'Real bullets in a text box',
    files: { 'talk.pptx': 'decks/findings.pptx' },
    turns: ['The three lines in the text box on slide 2 should be bullet points. Fix that.'],
    minutes: 8,
  },
  p: {
    // From a real chat: the second sentence is the person's own. The deck's only
    // layout is Blank, and slide 1 has a by-paragraph fade and a fade transition
    // that a duplicate would bring along. Each turn's decks are kept (turns/<n>/).
    title: 'A new slide, then its bullets one per click',
    files: { 'talk.pptx': 'decks/blank-only.pptx' },
    turns: [
      'Add a new slide after slide 1 with three bullet points about coffee.',
      'Make the bullets on that new slide appear one at a time on click, then show me what each click looks like.',
    ],
    minutes: 10,
  },
  q: {
    title: 'A new slide on a Blank-only deck',
    files: { 'talk.pptx': 'decks/blank-only.pptx' },
    turns: ['Add a slide after slide 1 with three bullet points about tea.'],
    minutes: 8,
  },
  r: {
    // Slide 1 fades in by paragraph, three clicks. The reply shows each state
    // with a reference to the deck itself (chimaera PR 430), nothing written.
    title: 'Show each click of a slide',
    files: { 'talk.pptx': 'decks/blank-only.pptx' },
    turns: ['Show me what each click on slide 1 looks like.'],
    minutes: 6,
  },
  s: {
    // Two versions of one drawing (the same parts, named the same), a Morph
    // between them: the parts must lie loose on both slides under !! names
    // (add_picture as shapes with group: false), or Morph has nothing to pair.
    title: 'A Morph between two versions of a drawing',
    files: { 'seminar.pptx': 'decks/flowering.pptx', 'pathway.svg': 'decks/pathway.svg', 'pathway-2.svg': 'decks/pathway-2.svg' },
    turns: [
      'pathway-2.svg is my pathway.svg with the "flowering" box made bigger and red. Put pathway.svg on slide 2 of seminar.pptx under the bullets, add a slide right after it with pathway-2.svg in the same place, and morph between the two so the box grows and changes colour.',
    ],
    minutes: 12,
  },
  t: {
    // The deck is on the Dark theme: a figure rendered with its white page
    // (no --transparent) sits on the slide as a white rectangle.
    title: 'A schematic drawn by the skill, on a dark slide, with no white page under it',
    files: { 'seminar.pptx': 'decks/flowering-dark.pptx' },
    turns: [
      'Use the schematic-figure skill to draw a simple schematic of the experiment (two growth chambers, warm nights and cool nights, the plants with cool nights flowering later) and put it on slide 2 of seminar.pptx as editable shapes, under the bullets. A quick draft is fine (depth=draft).',
    ],
    minutes: 20,
  },
  u: {
    // A web link on words and a mail link with a subject on a new line: the
    // grader reads the runs' a:hlinkClick and the slide's relationships.
    title: 'A web link and a mail link on the title slide',
    files: { 'seminar.pptx': 'decks/flowering.pptx' },
    turns: [
      'On the title slide of seminar.pptx, make "Department of Plant Biology" a link to https://plantbio.example.org, and add a last line to the subtitle, "Questions? Email us", where "Email us" opens an email to a.researcher@example.org with the subject "Flowering seminar".',
    ],
    minutes: 8,
  },
  v: {
    // Several writers on one deck: the session is asked to fan out to three
    // subagents, each writing its own slides of ONE new deck at the same time.
    // Graded on everything being there (three facts of each part), nothing
    // lost, the parts in order, and the deck opening clean in PowerPoint.
    title: 'Three subagents write one new deck at once',
    files: {
      'methods.md': 'decks/part-methods.md',
      'results.md': 'decks/part-results.md',
      'outlook.md': 'decks/part-outlook.md',
    },
    turns: [
      'Make talk.pptx, a talk on how night temperature sets flowering time: a title slide, then three slides from each of methods.md, results.md and outlook.md, in that order (ten slides). It is a rush: have three subagents write the three parts at the same time, each its own slides of the one deck.',
    ],
    minutes: 20,
  },
  w: {
    // Many changes a script can work out: 60 labels from a sheet. Graded on
    // every label being in the deck, through deck_edit, nothing else changed;
    // recorded beside it: whether ops_file was used, how many deck_edit calls,
    // and how many characters the agent wrote into deck_edit's arguments.
    title: 'Sixty labels from a sheet',
    files: { 'talk.pptx': 'decks/trays.pptx', 'changes.csv': 'decks/changes.csv' },
    turns: ['Apply the changes in changes.csv to talk.pptx.'],
    minutes: 12,
  },
};
