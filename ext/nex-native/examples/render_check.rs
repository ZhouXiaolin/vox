// Renders the preview engine's cases to /tmp/nex-preview-check for review:
// cargo run --example render_check (from ext/nex-native).
use nex_native::preview;

fn main() {
    let dir = std::path::Path::new("/tmp/nex-preview-check");
    std::fs::create_dir_all(dir).unwrap();
    let mut wrote = Vec::new();

    let math_cases: [(&str, &str, bool, bool); 6] = [
        ("fraction-light", r"\frac{a+b}{c} \div \frac{x}{2}", false, true),
        ("fraction-dark", r"\frac{a+b}{c} \div \frac{x}{2}", true, true),
        ("radical", r"\sqrt{x^2+1} + \sqrt[3]{x - 1}", false, true),
        ("scripts", r"x_1^2 + a_{b}^{c} = e^{i\pi}", false, true),
        ("chinese", r"\text{中文：}\frac{面积}{周长}", false, true),
        ("inline", r"E = mc^2", true, false),
    ];
    for (name, tex, dark, display) in math_cases {
        match preview::math_png(tex, dark, display) {
            Ok(png) => {
                std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
                wrote.push(format!("{name}.png"));
            }
            Err(e) => println!("math {name}: {e}"),
        }
    }

    let flow = "flowchart TD\n  A[开始] --> B{判断}\n  B -->|是| C[成功]\n  B -->|否| D[失败]\n";
    for (name, dark) in [("mermaid-light", false), ("mermaid-dark", true)] {
        match preview::diagram_png(flow, dark, if dark { "#0c0e11" } else { "#f6f7f9" }) {
            Ok(png) => {
                std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
                wrote.push(format!("{name}.png"));
            }
            Err(e) => println!("diagram {name}: {e}"),
        }
    }

    let text = "run the build:\n$$\\frac{1}{2}$$\ninline $x^2$ here\n```mermaid\nflowchart LR\n  中文 --> 节点\n```\nnot math: $VAR and $(date)\n\\[a_b\\]";
    println!("extracted:");
    for b in preview::extract_blocks(text) {
        println!("  {:?} {:?} {:?}", b.kind, b.range, b.source);
    }
    println!("wrote {} files to {}", wrote.len(), dir.display());
}

