use super::*;
use crate::compile::{compile, Input};
use crate::judge::Verdict;

pub fn make(html: &str, w: f32) -> (Tape, Verdict) {
    let i = Input {
        url: "https://a.com/x",
        css: &Map::default(),
        env: Env { w, h: 600.0, scale: 1.0, dark: false },
        sizes: &Map::default(),
        toggled: &Default::default(),
        status: 200,
        partial: false,
    };
    let (t, _, v) = compile(&format!("<style>body{{margin:0;font:10px/20px Arial}}</style>{html}"), &i);
    (t, v)
}

/// Where a word is: left, baseline, colour of the box right behind it.
fn at(t: &Tape, word: &str) -> (f32, f32) {
    let o = t.ops.iter().find(|o| o.kind == Kind::Text && t.text_of(o).contains(word)).unwrap_or_else(|| panic!("{word} is missing"));
    (o.x.round(), o.y.round())
}

/// Every box with this background: x, y, w, h.
fn boxes(t: &Tape, bg: u32) -> Vec<[f32; 4]> {
    t.ops.iter().filter(|o| o.kind == Kind::Box && t.decos[o.a as usize].bg == 0xFF00_0000 | bg).map(|o| [o.x, o.y, o.w, o.h].map(f32::round)).collect()
}

#[test]
fn a_logo_fits_the_height_of_its_box() {
    // The link is an inline element around blocks: the share of the height is the outer box's.
    let (t, _) = make("<div style='height:60px;width:166px;overflow:hidden'><a href=/><figure style='height:100%;width:100%;margin:0'><span style='display:flex;flex-direction:column;align-items:flex-start;width:100%;height:100%'><svg style='height:100%;width:auto' viewBox='0 0 166 60'></svg></span></figure></a></div>", 300.0);
    let o = t.ops.iter().find(|o| o.kind == Kind::Pic).unwrap();
    assert_eq!([o.x, o.y, o.w, o.h].map(f32::round), [0.0, 0.0, 166.0, 60.0]);
}
#[test]
fn margins_collapse() {
    let (t, _) = make("<div style='background:#010101;margin-top:5px'><p style='margin:30px 0'>a</p><p style='margin:10px 0 40px'>b</p></div><p style='margin:0;background:#020202'>c", 200.0);
    assert_eq!(boxes(&t, 0x010101), [[0.0, 30.0, 200.0, 70.0]]);
    assert_eq!(boxes(&t, 0x020202), [[0.0, 140.0, 200.0, 20.0]]);
    let (t, _) = make("<div style='background:#010101;padding:1px'><p style='margin:30px 0'>a</p></div>", 200.0);
    assert_eq!(boxes(&t, 0x010101), [[0.0, 0.0, 200.0, 82.0]]);
}

#[test]
fn widths() {
    let (t, _) = make("<div style='max-width:100px;margin:0 auto;padding:0 10px;background:#010101'>a</div><div style='box-sizing:border-box;width:50%;padding:10px;background:#020202'>b</div>", 300.0);
    assert_eq!(boxes(&t, 0x010101), [[90.0, 0.0, 120.0, 20.0]]);
    assert_eq!(boxes(&t, 0x020202), [[0.0, 20.0, 150.0, 40.0]]);
}

#[test]
fn lines_wrap_and_align() {
    let (t, _) = make("<p style='margin:0;width:60px'>aaaa bbbb cccc <b>dddd</b>eeee</p><p style='margin:0;text-align:right'>end</p>", 100.0);
    assert_eq!(at(&t, "aaaa").1, at(&t, "bbbb").1);
    assert_eq!(at(&t, "cccc").1 - at(&t, "aaaa").1, 20.0);
    // No break inside a word, even where its style changes.
    assert_eq!(at(&t, "dddd").1, at(&t, "eeee").1);
    assert_eq!(at(&t, "dddd").0, 0.0);
    let e = t.ops.iter().find(|o| t.text_of(o) == "end").unwrap();
    assert_eq!((e.x + e.w).round(), 100.0);
    assert_eq!(t.text.trim_end(), "aaaa bbbb cccc ddddeeee \nend");
}

#[test]
fn floats_push_lines() {
    let (t, _) = make("<div style='float:right;width:40px;height:30px;background:#010101'></div><p style='margin:0'>aa bb cc dd ee ff gg hh ii jj kk</p><div style='clear:both'>end</div>", 100.0);
    assert_eq!(boxes(&t, 0x010101), [[60.0, 0.0, 40.0, 30.0]]);
    assert!(t.ops.iter().filter(|o| o.kind == Kind::Text && o.y < 40.0).all(|o| o.x + o.w <= 60.0));
    assert!(at(&t, "end").1 > 40.0);
}

#[test]
fn flex_shares() {
    let (t, _) = make(
        "<div style='display:flex;gap:10px;align-items:center'><b style='flex:1;background:#010101'>a</b><b style='flex:2;height:60px;background:#020202'>b</b><i style='width:20px;flex:none;background:#030303'>c</i></div>\
         <div style='display:flex;justify-content:space-between'><i style='background:#040404;width:10px'>x</i><i style='background:#040404;width:10px'>y</i></div>\
         <div style='display:flex;flex-direction:column;height:100px'><i style='flex:1;background:#050505'>x</i><i>y</i></div>",
        190.0,
    );
    assert_eq!(boxes(&t, 0x010101), [[0.0, 20.0, 50.0, 20.0]]);
    assert_eq!(boxes(&t, 0x020202), [[60.0, 0.0, 100.0, 60.0]]);
    assert_eq!(boxes(&t, 0x030303), [[170.0, 20.0, 20.0, 20.0]]);
    assert_eq!(boxes(&t, 0x040404).iter().map(|b| b[0]).collect::<Vec<_>>(), [0.0, 180.0]);
    assert_eq!(boxes(&t, 0x050505), [[0.0, 80.0, 190.0, 80.0]]);
}

#[test]
fn grid_tracks_and_areas() {
    let (t, _) = make(
        "<div style='display:grid;grid-template-columns:50px 1fr 1fr;gap:10px'><i style='background:#010101'>a</i><i style='background:#010101'>b</i><i style='background:#010101'>c</i><i style='grid-column:2/-1;background:#020202'>d</i></div>\
         <div style='display:grid;grid-template:\"h h\" \"n m\" / 40px 1fr'><i style='grid-area:m;background:#030303'>m</i><i style='grid-area:h;background:#040404'>h</i><i style='grid-area:n'>n</i></div>\
         <div style='display:grid;grid-template-columns:repeat(auto-fill,minmax(80px,1fr))'><i style='background:#050505'>1</i><i>2</i><i style='background:#050505'>3</i></div>",
        170.0,
    );
    assert_eq!(boxes(&t, 0x010101), [[0.0, 0.0, 50.0, 20.0], [60.0, 0.0, 50.0, 20.0], [120.0, 0.0, 50.0, 20.0]]);
    assert_eq!(boxes(&t, 0x020202), [[60.0, 30.0, 110.0, 20.0]]);
    assert_eq!(boxes(&t, 0x040404), [[0.0, 50.0, 170.0, 20.0]]);
    assert_eq!(boxes(&t, 0x030303), [[40.0, 70.0, 130.0, 20.0]]);
    assert_eq!(boxes(&t, 0x050505), [[0.0, 90.0, 85.0, 20.0], [0.0, 110.0, 85.0, 20.0]]);
}

#[test]
fn tables() {
    let (t, _) = make(
        "<table style='width:200px;border-spacing:0;font-size:10px;line-height:20px'><tr><td style='width:50px;padding:0;background:#010101'>a<td rowspan=2 style='padding:0;background:#020202'>b<tr><td style='padding:0;height:60px;background:#030303'>c</table>",
        400.0,
    );
    assert_eq!(boxes(&t, 0x010101), [[0.0, 0.0, 50.0, 20.0]]);
    assert_eq!(boxes(&t, 0x020202), [[50.0, 0.0, 150.0, 80.0]]);
    assert_eq!(boxes(&t, 0x030303), [[0.0, 20.0, 50.0, 60.0]]);
    // In the middle of its cell.
    assert_eq!(at(&t, "b").1, at(&t, "a").1 + 30.0);
}

#[test]
fn out_of_flow() {
    let (t, _) = make(
        "<div style='position:relative;height:100px;background:#010101'><i style='position:absolute;right:10px;bottom:5px;width:20px;height:20px;background:#020202'></i>a</div>\
         <div style='position:fixed;bottom:0;left:0;right:0'>cookies</div><i style='position:absolute;width:1px;height:1px;overflow:hidden'>aloud</i>",
        200.0,
    );
    assert_eq!(boxes(&t, 0x020202), [[170.0, 75.0, 20.0, 20.0]]);
    assert!(!t.text.contains("cookies") && !t.text.contains("aloud"));
}

#[test]
fn lists_and_code() {
    let (t, _) = make("<ol start=3><li>x<li value=9>y</ol><pre style='margin:0'>a  b\n  c</pre>", 200.0);
    assert!(at(&t, "3.").0 < 40.0 && at(&t, "x").0 == 40.0);
    assert!(at(&t, "9.").1 == at(&t, "y").1);
    assert!(t.ops.iter().any(|o| o.kind == Kind::Text && t.text_of(o) == "a  b"));
    assert!(at(&t, "  c").1 > at(&t, "a  b").1);
    assert_eq!(number(1994, Marker::LowerRoman), "mcmxciv");
    assert_eq!(number(28, Marker::UpperAlpha), "AB");
}

#[test]
fn links_and_details() {
    let (t, _) = make("<p style='margin:0'><a href=/b>go</a></p><details><summary>more</summary>secret</details><button>press</button>", 200.0);
    assert_eq!(t.link_at(3.0, 12.0), Some(&Link::Go("https://a.com/b".into())));
    assert!(matches!(t.link_at(20.0, 32.0), Some(Link::Toggle(_))));
    assert!(!t.text.contains("secret"));
    let (x, y) = at(&t, "press");
    assert!(matches!(t.link_at(x + 2.0, y - 2.0), Some(Link::More(_))));
}

#[test]
fn drawings_and_stacks() {
    // Missing quotes and variables are mended; without a size a drawing fills its box.
    let (t, _) = make("<div style='width:200px'><svg viewBox=\"0 0 100 20\"><rect width=100 height=20 fill=\"var(--x)\"/></svg></div>", 400.0);
    let o = t.ops.iter().find(|o| o.kind == Kind::Pic).unwrap();
    assert_eq!((o.w, o.h), (200.0, 40.0));
    let Src::Svg(s) = &t.pics[o.a as usize].src else { panic!() };
    assert!(s.contains("width=\"100\" height=\"20\" fill=\"#000000\"/>"), "{s}");
    // Floats under one another are as wide as the widest, not as all together.
    let (t, _) = make("<div style='float:left;background:red'><p style='float:left;clear:left;width:90px'>a</p><p style='float:left;clear:left;width:60px'>b</p></div>", 400.0);
    assert!((t.ops[0].w - 90.0).abs() < 0.1, "{}", t.ops[0].w);
}

#[test]
fn glued_areas() {
    let (t, _) = make("<div style='display:grid;grid-template:\"a.b\"1fr/50px 10px minmax(0,1fr)'><p style='grid-area:b'>b</p><p style='grid-area:a'>a</p></div>", 400.0);
    let x = |s: &str| t.ops.iter().find(|o| o.kind == Kind::Text && t.text_of(o) == s).unwrap().x;
    assert_eq!((x("a"), x("b")), (0.0, 60.0));
    // A table grows to what it holds.
    let (t, _) = make("<table style='width:50px;background:red'><td><img width=90 height=5 src=a.png></table>", 400.0);
    assert!(t.ops[0].w > 90.0);
}

#[test]
fn hangs_on_a_word() {
    let (t, _) = make("<div style='position:relative'>one <span style='position:relative'>two<i style='position:absolute;inset:0;background:red'></i></span> three</div>", 400.0);
    assert!(t.ops.iter().filter(|o| o.kind == Kind::Box).all(|o| o.w < 50.0));
}

#[test]
fn hostile_pages_end() {
    // Pages are made on a thread with this much stack.
    let t = std::thread::Builder::new().stack_size(crate::view::STACK).spawn(|| {
    make(&"<div>".repeat(5000), 200.0);
    make(&"<div style='display:flex'><div style='display:flex;align-items:center'>".repeat(150), 200.0);
    make(&"<table><td>".repeat(150), 200.0);
    make("<table><td colspan=99999 rowspan=99999>x</table><div style='display:grid;grid-template-columns:repeat(99999,1px)'><i style='grid-column:9999/span 9999'>x</i></div>", 200.0);
    make("<p style='width:0;overflow-wrap:anywhere'>漢字ab <b>é</b></p><p style='font-size:1e9px'>x<p style='width:-5px;margin:-1e9px'>y", 0.0);
    });
    t.unwrap().join().unwrap();
}

mod handover {
    use super::*;

    fn why(html: &str) -> Option<String> {
        match make(html, 1000.0).1 {
            Verdict::Yes => None,
            Verdict::No(s) => Some(s),
        }
    }

    #[test]
    fn stays_for_text() {
        let text = "<p>Some words that make a page worth reading here.</p>".repeat(30);
        assert_eq!(why(&text), None);
        assert_eq!(why("<h1>Example Domain</h1><p>For use in examples."), None);
        assert_eq!(why(&format!("<script>{}</script><input type=search>{text}", "x".repeat(50_000))), None);
    }

    #[test]
    fn a_comment_form_is_not_the_page() {
        let form = "<form>".to_string() + &"<input>".repeat(7) + "</form>";
        let text = "<p>Some words that make a page worth reading here.</p>";
        assert_eq!(why(&format!("{}{form}", text.repeat(120))), None);
        assert!(why(&format!("{}{form}", text.repeat(20))).unwrap().contains("form"));
    }

    #[test]
    fn leaves_a_shredded_column() {
        let text = "<p>Some words that make a page worth reading here.</p>".repeat(30);
        let w = why(&format!("<div style='width:0;overflow-wrap:anywhere'>{text}</div>{text}"));
        assert!(w.as_deref().is_some_and(|w| w.contains("narrow")), "{w:?}");
    }

    #[test]
    fn leaves_what_needs_more() {
        let text = "<p>Some words that make a page worth reading here.</p>".repeat(30);
        for (page, word) in [
            ("<div id=root></div><script src=a.js></script>".to_string(), "script"),
            (format!("{text}<form><input type=password></form>"), "password"),
            (format!("<div style='opacity:0'>{text}{text}{text}{text}{text}</div><script src=x></script>{text}"), "hidden"),
            ("<frameset><frame src=a></frameset>".to_string(), "frames"),
            (format!("<svg><text x=1>{}</text></svg>{text}", "words ".repeat(20)), "drawings"),
            (format!("<div style='background:#222;color:#111'>{text}</div>"), "background"),
            (format!("{text}{}", "<video width=300 height=200></video>".repeat(5)), "videos"),
            ("<canvas></canvas>".to_string(), "drawn"),
            ("<iframe width=800 height=600></iframe>".to_string(), "player"),
            (format!("<div style='height:20px'>{text}</div>{text}"), "text lies on text"),
            (format!("<div style='height:20px;overflow:hidden'>{text}</div>x"), "cut off"),
            (format!("<p>{}", "هذه صفحة للقراءة ".repeat(50)), "letters"),
            (format!("{}{text}", "<button>Do</button>".repeat(40)), "application"),
        ] {
            let w = why(&page);
            assert!(w.as_deref().is_some_and(|w| w.contains(word)), "{word}: {w:?}");
        }
    }
}
