import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Draws the core's snapshot and turns touches/keys into terminal input. The grid lives in Rust;
/// this view only paints style runs at cell positions.
final class TerminalGridView: UIView, UIKeyInput, UITextInputTraits {
    weak var controller: TerminalController?
    var onGridSize: ((UInt16, UInt16) -> Void)?
    var accessory: UIView?

    private var font = UIFont.monospacedSystemFont(ofSize: 13, weight: .regular)
    private var boldFont = UIFont.monospacedSystemFont(ofSize: 13, weight: .bold)
    private var cell = CGSize(width: 8, height: 16)
    private var pinchStart: CGFloat = 13

    func setFontSize(_ size: CGFloat) {
        guard size != font.pointSize || cell.width == 8 else { return }
        font = .monospacedSystemFont(ofSize: size, weight: .regular)
        boldFont = .monospacedSystemFont(ofSize: size, weight: .bold)
        let w = ("W" as NSString).size(withAttributes: [.font: font]).width
        cell = CGSize(width: ceil(w * 100) / 100, height: ceil(font.lineHeight))
        setNeedsLayout()
        setNeedsDisplay()
    }
    private var snapshot: TermSnapshot?
    private var scrollRemainder: CGFloat = 0
    static let background = UIColor(red: 0x12 / 255, green: 0x12 / 255, blue: 0x14 / 255, alpha: 1)

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = Self.background
        isOpaque = true
        contentMode = .redraw
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        addGestureRecognizer(UIPanGestureRecognizer(target: self, action: #selector(panned(_:))))
        addGestureRecognizer(UILongPressGestureRecognizer(target: self, action: #selector(longPressed(_:))))
        addGestureRecognizer(UIPinchGestureRecognizer(target: self, action: #selector(pinched(_:))))
        isAccessibilityElement = true
        accessibilityTraits = .allowsDirectInteraction
        accessibilityIdentifier = "terminal"
    }

    required init?(coder: NSCoder) { fatalError() }

    func refresh() {
        snapshot = controller?.terminal?.snapshot()
        accessibilityValue = controller?.terminal?.text().joined(separator: "\n")
        setNeedsDisplay()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let cols = max(1, Int(bounds.width / cell.width))
        let rows = max(1, Int(bounds.height / cell.height))
        onGridSize?(UInt16(min(cols, 500)), UInt16(min(rows, 300)))
    }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        ctx.setFillColor(Self.background.cgColor)
        ctx.fill(bounds)
        guard let snap = snapshot else { return }
        for (r, row) in snap.rows.enumerated() {
            let y = CGFloat(r) * cell.height
            for run in row.runs {
                let x = CGFloat(run.col) * cell.width
                let width = CGFloat(run.text.count) * cell.width
                let bg = run.bg.ui
                if bg != Self.background {
                    ctx.setFillColor(bg.cgColor)
                    ctx.fill(CGRect(x: x, y: y, width: width, height: cell.height))
                }
                var attrs: [NSAttributedString.Key: Any] = [
                    .font: run.bold ? boldFont : font,
                    .foregroundColor: run.dim ? run.fg.ui.withAlphaComponent(0.6) : run.fg.ui,
                ]
                if run.underline { attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue }
                if run.strike { attrs[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
                if run.italic { attrs[.obliqueness] = 0.15 }
                (run.text as NSString).draw(at: CGPoint(x: x, y: y), withAttributes: attrs)
            }
        }
        // mosh local echo: predicted characters, underlined until the server confirms them.
        for p in snap.predictions {
            let r = CGRect(x: CGFloat(p.col) * cell.width, y: CGFloat(p.row) * cell.height, width: cell.width, height: cell.height)
            ctx.setFillColor(Self.background.cgColor)
            ctx.fill(r)
            (p.text as NSString).draw(at: r.origin, withAttributes: [
                .font: font, .foregroundColor: UIColor.white,
                .underlineStyle: NSUnderlineStyle.single.rawValue,
            ])
        }
        if snap.cursorVisible {
            let c = CGRect(x: CGFloat(snap.cursorCol) * cell.width, y: CGFloat(snap.cursorRow) * cell.height,
                           width: cell.width, height: cell.height)
            ctx.setFillColor(UIColor(Theme.accent).withAlphaComponent(isFirstResponder ? 0.7 : 0.3).cgColor)
            ctx.fill(c)
        }
    }

    // MARK: gestures

    @objc private func tapped() {
        if isFirstResponder { resignFirstResponder() } else { becomeFirstResponder() }
    }

    @objc private func panned(_ g: UIPanGestureRecognizer) {
        let dy = g.translation(in: self).y + scrollRemainder
        let lines = Int32(dy / cell.height)
        scrollRemainder = dy - CGFloat(lines) * cell.height
        if lines != 0 { controller?.scroll(lines) }
        g.setTranslation(.zero, in: self)
        if g.state == .ended { scrollRemainder = 0 }
    }

    @objc private func pinched(_ g: UIPinchGestureRecognizer) {
        if g.state == .began { pinchStart = font.pointSize }
        let size = min(28, max(8, (pinchStart * g.scale).rounded()))
        if size != font.pointSize { controller?.fontSize = size }
    }

    @objc private func longPressed(_ g: UILongPressGestureRecognizer) {
        guard g.state == .began else { return }
        let menu = UIEditMenuInteraction(delegate: nil)
        addInteraction(menu)
        menu.presentEditMenu(with: UIEditMenuConfiguration(identifier: nil, sourcePoint: g.location(in: self)))
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        action == #selector(paste(_:)) || action == #selector(copy(_:))
    }

    override func paste(_ sender: Any?) {
        if let s = UIPasteboard.general.string { controller?.paste(s) }
    }

    override func copy(_ sender: Any?) {
        // Terminal screens can hold secrets: keep the copy on this device and let it expire.
        guard let text = controller?.terminal?.text().joined(separator: "\n") else { return }
        UIPasteboard.general.setItems([[UTType.plainText.identifier: text]],
                                      options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(120)])
    }

    // MARK: keyboard

    override var canBecomeFirstResponder: Bool { true }
    override var inputAccessoryView: UIView? { accessory }
    var hasText: Bool { true }
    var autocorrectionType: UITextAutocorrectionType = .no
    var autocapitalizationType: UITextAutocapitalizationType = .none
    var spellCheckingType: UITextSpellCheckingType = .no
    var smartQuotesType: UITextSmartQuotesType = .no
    var smartDashesType: UITextSmartDashesType = .no
    var smartInsertDeleteType: UITextSmartInsertDeleteType = .no
    var keyboardAppearance: UIKeyboardAppearance = .dark

    func insertText(_ text: String) { controller?.type(text) }
    func deleteBackward() { controller?.key(.backspace) }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        var handled = false
        for p in presses {
            guard let key = p.key else { continue }
            let mods = KeyMods(ctrl: key.modifierFlags.contains(.control),
                               alt: key.modifierFlags.contains(.alternate),
                               shift: key.modifierFlags.contains(.shift))
            let special: TermKey? = switch key.keyCode {
            case .keyboardUpArrow: .up
            case .keyboardDownArrow: .down
            case .keyboardLeftArrow: .left
            case .keyboardRightArrow: .right
            case .keyboardEscape: .escape
            case .keyboardTab: .tab
            case .keyboardHome: .home
            case .keyboardEnd: .end
            case .keyboardPageUp: .pageUp
            case .keyboardPageDown: .pageDown
            case .keyboardDeleteForward: .delete
            default: nil
            }
            if let special {
                try? controller?.terminal?.sendKey(key: special, mods: mods)
                handled = true
            } else if mods.ctrl || mods.alt, let ch = key.charactersIgnoringModifiers.first {
                try? controller?.terminal?.sendKey(key: .char(c: String(ch)), mods: mods)
                handled = true
            }
        }
        if !handled { super.pressesBegan(presses, with: event) }
    }
}

private extension Rgb {
    var ui: UIColor { UIColor(red: CGFloat(r) / 255, green: CGFloat(g) / 255, blue: CGFloat(b) / 255, alpha: 1) }
}

/// Holds the grid above the keyboard by UIKit's keyboard layout guide. SwiftUI's own keyboard
/// avoidance sometimes left the screen short by about the key bar's height (the key bar is the
/// keyboard's input accessory), a dead band between the last row and the key bar; the guide
/// follows the keyboard's real frame, accessory included.
final class TerminalGridContainer: UIView {
    let grid = TerminalGridView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = TerminalGridView.background
        addSubview(grid)
        grid.translatesAutoresizingMaskIntoConstraints = false
        // With the keyboard down the grid runs to the bottom edge (under the home indicator),
        // as it did before.
        keyboardLayoutGuide.usesBottomSafeArea = false
        NSLayoutConstraint.activate([
            grid.topAnchor.constraint(equalTo: topAnchor),
            grid.leadingAnchor.constraint(equalTo: leadingAnchor),
            grid.trailingAnchor.constraint(equalTo: trailingAnchor),
            grid.bottomAnchor.constraint(equalTo: keyboardLayoutGuide.topAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }
}

struct TerminalGrid: UIViewRepresentable {
    let controller: TerminalController

    func makeUIView(context: Context) -> TerminalGridContainer {
        let container = TerminalGridContainer()
        let v = container.grid
        v.controller = controller
        v.setFontSize(controller.fontSize)
        v.onGridSize = { [weak controller] c, r in Task { @MainActor in controller?.resize(cols: c, rows: r) } }
        let bar = UIHostingController(rootView: KeyBar(controller: controller))
        bar.view.frame = CGRect(x: 0, y: 0, width: 0, height: 46)
        bar.view.autoresizingMask = .flexibleWidth
        bar.sizingOptions = []
        context.coordinator.bar = bar
        v.accessory = bar.view
        DispatchQueue.main.async { v.becomeFirstResponder() }
        return container
    }

    func updateUIView(_ container: TerminalGridContainer, context: Context) {
        let v = container.grid
        _ = controller.frame  // observe redraw ticks
        v.setFontSize(controller.fontSize)
        v.refresh()
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { var bar: UIHostingController<KeyBar>? }
}
