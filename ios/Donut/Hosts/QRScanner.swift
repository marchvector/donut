import SwiftUI
import AVFoundation


/// Scans the Mac's enrolment QR (DESIGN §8.5; format docs/ENROLMENT-QR.md). Only QR codes are read;
/// the payload is validated by `Enrolment.parse` and shown for confirmation, never applied
/// silently. Nothing is fetched: a URL in a QR is just a refused payload.
struct EnrolmentScanSheet: View {
    let onConfirm: (Enrolment) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var payload: Enrolment?
    @State private var failure: String?
    @State private var denied = false

    var body: some View {
        NavigationStack {
            VStack(spacing: 12) {
                if let payload {
                    Form {
                        Section("The Mac says") {
                            LabeledContent("Host", value: payload.host)
                            LabeledContent("Port", value: String(payload.port))
                            LabeledContent("User", value: payload.user)
                            LabeledContent("Home", value: payload.home)
                            Text(verbatim: payload.pin).font(Theme.monoSmall)
                        }
                        Section {
                            Button("Use these") { onConfirm(payload); dismiss() }
                            Button("Scan again", role: .cancel) { self.payload = nil }
                        } footer: {
                            Text("Check the fingerprint matches the one shown on the Mac.")
                        }
                    }
                } else if denied {
                    ContentUnavailableView("Camera off", systemImage: "camera", description: Text("Allow camera access in Settings, or type the values instead."))
                } else {
                    QRCameraView { text in
                        do { payload = try parseEnrolment(text: text); failure = nil } catch { failure = String(describing: error) }
                    }
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .padding()
                    Text(failure ?? "Point the camera at the QR from herdr-mobile-enrol.")
                        .font(.footnote).foregroundStyle(failure == nil ? Theme.dim : Theme.danger)
                        .padding(.horizontal)
                }
            }
            .navigationTitle("Scan enrolment QR")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .task {
                switch AVCaptureDevice.authorizationStatus(for: .video) {
                case .notDetermined: denied = !(await AVCaptureDevice.requestAccess(for: .video))
                case .authorized: denied = false
                default: denied = true
                }
            }
        }
    }
}

/// A camera preview that reports each QR string it sees (once per distinct string).
struct QRCameraView: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        let c = ScannerController()
        c.onCode = onCode
        return c
    }

    func updateUIViewController(_ vc: ScannerController, context: Context) { vc.onCode = onCode }

    final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        var onCode: ((String) -> Void)?
        private let session = AVCaptureSession()
        private var preview: AVCaptureVideoPreviewLayer?
        private var last: String?

        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .black
            guard let device = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: device),
                  session.canAddInput(input) else { return } // the Simulator has no camera: the preview stays black
            session.addInput(input)
            let output = AVCaptureMetadataOutput()
            guard session.canAddOutput(output) else { return }
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]
            let layer = AVCaptureVideoPreviewLayer(session: session)
            layer.videoGravity = .resizeAspectFill
            view.layer.addSublayer(layer)
            preview = layer
        }

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            preview?.frame = view.bounds
        }

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            let s = session
            DispatchQueue.global(qos: .userInitiated).async { if !s.isRunning { s.startRunning() } }
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            let s = session
            DispatchQueue.global(qos: .userInitiated).async { if s.isRunning { s.stopRunning() } }
        }

        nonisolated func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
            let codes = objects.compactMap { ($0 as? AVMetadataMachineReadableCodeObject)?.stringValue }
            MainActor.assumeIsolated {
                guard let code = codes.first, code != last else { return }
                last = code
                onCode?(code)
            }
        }
    }
}
