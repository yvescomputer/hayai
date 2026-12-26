// Words for the chat and the page of text, the same in all three frameworks. The Rust ones read the lines with quotes.
const PROSE = [
"The **render thread** keeps a copy of everything on screen, so scrolling never waits for `app code`.",
"Input is sampled as late as it can be, which is what makes a list feel like it hangs from the finger.",
"Most apps draw the *same* picture again and again; the trick is to notice, and to do nothing at all.",
"A paragraph is shaped **once**, kept, and only broken into lines again when its width changes.",
"What cannot be seen should not cost anything, and what can be seen should cost it only once.",
"Memory that is touched in order is close to free, and memory that is not is where the time goes.",
"Measure first: the part that *looks* slow is rarely the part that `is` slow.",
"A frame at 240 Hz has a little over four milliseconds, and the compositor wants some of them for itself.",
"Springs have no end, they only get too small to see, so somebody has to decide when to stop.",
"The best cache is a value that never changes, and the second best is one that **knows** when it did.",
"Glyphs are drawn at four places within a pixel, which is enough for the eye and four times the memory.",
"If two threads need a lock to talk, give them a queue; if they need a queue, ask whether they have to talk.",
];
