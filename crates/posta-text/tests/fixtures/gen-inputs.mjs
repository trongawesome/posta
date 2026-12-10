// Writes inputs.json for record.mjs: realistic composer HTML (what Postiz's
// Tiptap editor stores), plain text, and the edge cases each helper branches on.
//   node gen-inputs.mjs > inputs.json
const lorem =
  'Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.';
const mention = (id, label) =>
  `<span data-type="mention" class="mention" data-mention-id="${id}" data-mention-label="${label}">@${label}</span>`;

const html = [
  '',
  'plain text without tags',
  'plain text\nwith a newline',
  '<p>Hello world</p>',
  '<p>Hello <strong>bold</strong> and <u>underline</u></p><p>Second paragraph</p>',
  '<h1>Title</h1><h2>Subtitle</h2><h3>Third</h3><p>body</p>',
  '<h1>Title with <strong>bold</strong></h1><p>after</p>',
  '<ul><li><p>one</p></li><li><p>two<br>more</p></li></ul>',
  '<ul><li>a</li><li>b</li></ul><p>after list</p>',
  '<p>before</p><ul><li><p>x</p></li></ul>',
  '<li>orphan item</li>',
  '<p>Visit <a href="https://postiz.com/pricing?x=1&amp;y=2" target="_blank" rel="noopener noreferrer nofollow">our site</a> now</p>',
  '<p><a href="https://a.com">x</a> and <a href="https://b.com/path">y</a></p>',
  '<p>Hi ' + mention('12345', 'Nevo David') + ' !</p>',
  '<p>' + mention('@handle.bsky.social', 'handle.bsky.social') + ' and ' + mention('987', '@here') + '</p>',
  '<p>' + mention('42', 'Org @Name') + ' ' + mention('43', '@everyone') + '</p>',
  '<p><strong>Bold ' + mention('1', 'Someone') + ' text</strong></p>',
  '<p>Café 😀 👨‍👩‍👧 日本語 עברית Москва</p>',
  '<p><strong>Café 😀 Москва 2024</strong></p>',
  '<p><u>Ünïcödé 123 and ABC</u></p>',
  '<p><strong>ſ K k s</strong> <u>ſ K</u></p>',
  '<p>a &lt; b &gt; c &amp; d &nbsp; &quot;q&quot; &#39;s</p>',
  'a < b > c',
  '< not a tag',
  '<<>>',
  '<p>unclosed <strong>bold',
  '<p>unclosed paragraph',
  '</p>stray close',
  '<p></p>',
  '<p><br></p>',
  '<p>line1<br>line2<br/>line3</p>',
  '<p>a</p>\n<p>b</p>',
  '<div>div block</div><p>p</p>',
  '<pre>code block</pre>',
  '<p>x</p><pre>pre text</pre>',
  '<P>Upper case tag</P><STRONG>LOUD</STRONG>',
  '<p dir="ltr">with dir</p>',
  '<p class="x" style="color:red">styled</p>',
  '<img src="https://a.com/x.png" alt="pic">',
  '<p>text <img src="https://cdn.postiz.com/a.jpg" alt="a photo"> more</p>',
  '<img src="data:image/png;base64,AAA" alt="data">',
  '<img src="https://a.com/q.png" alt="say &quot;hi&quot;">',
  '<img alt="no src">',
  '<img src="http://a.com/x.png">',
  '<a title="x > y" href="https://a.com">quoted gt</a>',
  '<p title="a < b">attr lt</p>',
  '<p><strong>https://postiz.com/blog</strong> bold link</p>',
  '<p><strong>see postiz.com and 123</strong></p>',
  '<p><u>Under 123 https://x.com/a</u></p>',
  '<p><strong>bold <a href="https://a.com">link</a> rest</strong></p>',
  '<script>alert(1)</script><p>x</p>',
  '<style>p{color:red}</style><p>y</p>',
  '<!-- comment --><p>after comment</p>',
  '<table><tr><td>cell</td></tr></table>',
  '<td>bare cell</td>',
  '<noscript><p>ns</p></noscript>',
  '<xmp><p>raw</xmp>',
  '<textarea><b>t</b></textarea>',
  '<template><p>tpl</p></template>',
  '<p>tab\tand\nnewline</p>',
  '<p>  line sep   nbsp</p>',
  '<p>email me@x.com and a.b.com/path, more</p>',
  '<p>a "<b>" \'q\'</p>',
  '<a href="https://a.com">no close',
  '<p>&nbsp;</p>',
  '&nbsp;',
  '&amp;lt;',
  '<p>&amp;gt; literal</p>',
  '<h2>Heading two</h2>',
  '<h3>Heading three</h3>\n<p>x</p>',
  '<ul><li><p>item <strong>bold</strong></p></li><li><p><u>under</u></p></li></ul>',
  '<ul><li><p>' + mention('5', 'Five') + '</p></li></ul>',
  '<p>#hashtag @plain $cash</p>',
  '<p>🏳️‍🌈 flag</p>',
  '<b>b tag</b> <i>i</i> <em>em</em>',
  '<span>span only</span>',
  '<p>x<pre>inner</pre>y</p>',
  '<section><h4>H4</h4><blockquote>q</blockquote></section>',
  '<p>The 3 > 2 and 1 < 2</p>',
  '<a href="https://a.com/a_(b)">wiki</a>',
  '<strong></strong><u></u>',
  '<p><strong>multi\nline bold</strong></p>',
  '<h1></h1>',
  Array.from({ length: 40 }, (_, i) => `<p>${lorem} ${i}</p>`).join(''),
  '<p>' + 'a'.repeat(400) + '</p>',
  '<p>' + '😀'.repeat(150) + '</p>',
  '<p>' + '日本'.repeat(160) + '</p>',
  '<ul><li><p>outer</p><ul><li><p>nested</p></li></ul></li></ul>',
  "<a href='https://single.quoted.com'>single</a>",
  '<p>&AMP; &LT;tag&GT; &#x27; &apos; &copy; &euro;</p>',
  '<p>' + mention('7', 'Nested <b>bold</b>') + '</p>',
  '<span data-mention-id="9">no label attr</span>',
  '<p>Read more: https://postiz.com/blog/post?utm_source=x&amp;id=1.</p>',
  '<p><strong>Launch day!</strong> 🚀 Check <a href="https://postiz.com">postiz.com</a> #buildinpublic</p><p></p><p>— the team</p>',
  '<h1>Big news</h1><p>We shipped <u>three</u> things:</p><ul><li><p>Fast</p></li><li><p>Faster</p></li></ul><p>Thanks ' + mention('urn123', 'Postiz') + '</p>',
  '<p>a<br><br>b</p>',
  '<p>\r\nwindows\r\nlines</p>',
  '<p>null \u0000 char</p>',
  '<svg><title>t</title><circle r="1"/></svg><math><mi>x</mi></math>',
  '<p>x</p><!---->',
  '<p>broken <a href="https://a.com>link</a></p>',
  '<p>A&amp;B &amp;amp; C</p>',
];

const plain = [
  '',
  'Hello world',
  'Visit https://postiz.com now',
  'Visit https://postiz.com.',
  'see postiz.com and bit.ly/abc',
  'mail me@x.com',
  'https://a.com/1,https://b.com/2',
  "postiz-app's repo at github.com/gitroomhq/postiz-app's",
  '(see https://a.com/x)',
  'https://en.wikipedia.org/wiki/Foo_(bar) ok',
  'https://he.wikipedia.org/wiki/שלום and https://ru.wikipedia.org/wiki/Москва',
  'http://www.example.co.uk/path?q=1&amp;r=2#frag',
  'https://例え.jp/パス',
  'https://a.com/x&nbsp;y',
  'link https://maps.google.com/@1,2,3z!4m2;x\'y* end',
  'HTTPS://UPPER.COM/X',
  'two  spaces   here https://a.com  and',
  'line https://a.com \nnext',
  '<a href="https://a.com">https://a.com</a> after',
  'Text with emoji 😀 and café',
  '👨‍👩‍👧‍👦 family',
  '日本語のテキスト',
  'a.b.c.d.com',
  'https://x.com/user/status/123456789',
  'x.com, y.io; z.ai!',
  'file.txt and v1.2.3',
  'ftp://not.http.com',
  'www.postiz.com',
  'trailing https://a.com/path/',
  'https://a.com:8080/x',
  'K.com ſ.com',
  lorem,
  lorem.repeat(3),
  'a'.repeat(300),
  '😀'.repeat(150),
  '日本'.repeat(80),
  'Ünïcödé with combining é',
  '🏳️‍🌈',
  '#hashtag @mention $CASH',
  'tab\there',
  // emoji across Unicode versions: twemoji-parser 11 (what twitter-text 3.1
  // uses) predates the newer ones, which then count per code unit
  '🫠 melting (Unicode 14)',
  '🫨 shaking (Unicode 15)',
  '🐦‍🔥 phoenix (Unicode 15.1)',
  '👍🏽 👩🏽‍💻 🧑‍🤝‍🧑 🏳️‍⚧️',
  '1️⃣ #️⃣ 🇺🇸 🇬🇧 🏴󠁧󠁢󠁳󠁣󠁴󠁿',
  '© ™ ↔️ ☺ ❤ ❤️ ✔ ☀️',
  'ascii then emoji ' + '🎉'.repeat(140),
  // characters twitter-text treats as invalid
  'abc\u202Edef',
  'a\uFFFEb',
  'x'.repeat(20) + '\uFEFF' + 'y'.repeat(300),
  // decomposed text that NFC shortens
  'e\u0301'.repeat(200),
  'ﬁ ligature and Å (A + ring) A\u030A',
  '\u2028 line separators \u2029',
  '“quotes” – dashes — …',
];

// seeded random mixes of the pieces above, to reach combinations by chance
let seed = 20261210;
const rand = (n) => {
  seed = (seed * 1103515245 + 12345) % 2147483648;
  return seed % n;
};
const pieces = [
  '<p>', '</p>', '<strong>', '</strong>', '<u>', '</u>', '<h1>', '</h1>', '<h2>', '</h2>',
  '<ul>', '</ul>', '<li>', '</li>', '<br>', '<a href="https://a.com/x?y=1&amp;z=2">', '</a>',
  mention('id1', 'Name One'), 'text ', 'Ünï ', '😀', '🫠', ' https://postiz.com ', 'bit.ly/x ',
  '&amp;', '&lt;', '&gt;', '&nbsp;', '"', "'", '<', '>', '\n', ' ', 'k', 'ſ', '123',
  '<img src="https://a.com/i.png" alt="i">', '<pre>', '</pre>', '<!-- c -->', '<div>', '</div>',
];
for (let i = 0; i < 60; i++) {
  let h = '';
  const n = 3 + rand(25);
  for (let j = 0; j < n; j++) h += pieces[rand(pieces.length)];
  html.push(h);
}

const inputs = [];
const add = (fn, ...args) => inputs.push({ fn, args });

for (const h of html) {
  // the calls Postiz makes: post activity / comments (mention per provider),
  // calendar preview, editor counter, X tweets
  add('stripHtmlValidation', 'normal', h, true, false, false, null, false);
  add('stripHtmlValidation', 'normal', h, true, false, !/<\/?[a-z][\s\S]*>/i.test(h), 'linkedin', false);
  add('stripHtmlValidation', 'normal', h, false, false, false, null, false);
  add('stripHtmlValidation', 'normal', h, false, true, false, null, false);
  add('stripHtmlValidation', 'none', h, false, true, false, null, false);
  add('stripHtmlValidation', 'markdown', h, true, false, false, 'discord', false);
  add('stripHtmlValidation', 'markdown', h, true, false, false, null, false);
  add('stripHtmlValidation', 'html', h, true, false, false, 'x', false);
  add('stripHtmlValidation', 'html', h, true, false, false, null, true);
  add('convertToAscii', h);
  add('convertImages', h);
  add('convertMention', h, 'linkedin');
}
add('stripHtmlValidation', 'normal', '<p>kept as is</p>', true, false, true, null, false);
add('convertMention', '<p>' + mention('1', 'A') + '</p>', null);

for (const t of plain) {
  add('stripLinks', t);
  add('hasLinks', t);
  add('countLength', 'x', t);
  add('countLength', 'threads', t);
  add('countLength', 'linkedin', t);
  add('weightedLength', t);
  add('textSlicer', 'x', 280, t);
  add('textSlicer', 'x', 10, t);
  add('textSlicer', 'linkedin', 10, t);
  add('textSlicer', 'x', 4, t);
  add('textSlicer', 'x', 100, t);
}
for (const t of [...html, ...plain]) {
  add('isPlainText', t);
}

process.stdout.write(JSON.stringify(inputs, null, 0));
