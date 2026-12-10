// Writes src/twemoji_utf16.regex: twemoji-parser 11.0.2's emoji regex (the
// one twitter-text 3.1.0's parseTweet uses) rewritten to run on UTF-16 code
// units. JavaScript runs it without the `u` flag, on code units; the port
// maps each code unit to one char (a surrogate u to U+F0000 + (u - 0xD800),
// any other unit to itself) and runs this pattern over that, so match offsets
// are UTF-16 offsets and the alternation order is the original's.
//   node gen-twemoji.cjs <path to twemoji-parser/dist/lib/regex.js> > ../../src/twemoji_utf16.regex
const re = require(require('path').resolve(process.argv[2])).default;
const src = re.source.replace(/\\u([0-9a-fA-F]{4})/g, (_, hex) => {
  const u = parseInt(hex, 16);
  const cp = u >= 0xd800 && u <= 0xdfff ? 0xf0000 + (u - 0xd800) : u;
  return `\\x{${cp.toString(16).toUpperCase()}}`;
});
if (/\\[^x()\[\]|?*+.{}^$\\-]/.test(src)) throw new Error('unhandled escape in ' + src.match(/\\[^x]/));
process.stdout.write(src + '\n');
