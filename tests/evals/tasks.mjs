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
};
