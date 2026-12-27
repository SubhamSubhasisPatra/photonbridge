import SwiftUI

/// Capture format choice and manual exposure / focus / white balance.
struct ControlsPanel: View {
    @Environment(ReceiverModel.self) private var model

    var body: some View {
        let caps = model.capabilities
        let controls = model.controls
        Panel {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    SectionLabel(text: "Capture")
                    Picker("Frame-rate target", selection: Binding(get: { model.preferences.targetFPS }, set: { model.setTargetFPS($0) })) {
                        ForEach(CapturePreferences.frameRateOptions, id: \.self) { fps in
                            Text("\(fps) fps").tag(fps)
                        }
                    }
                    .pickerStyle(.segmented)
                    Picker("Largest size", selection: Binding(get: { model.preferences.resolutionLimit }, set: { model.setResolutionLimit($0) })) {
                        ForEach(ResolutionLimit.allCases) { limit in
                            Text(limit.title).tag(limit)
                        }
                    }
                    .pickerStyle(.segmented)
                    if let active = model.activeFormat {
                        Text("Selected: \(active.summary), \(active.format.isBinned ? "binned" : "unbinned"), FOV \(String(format: "%.1f°", active.format.fieldOfView))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if let note = model.selectionNote {
                        Text(note)
                            .font(.caption2)
                            .foregroundStyle(.yellow)
                    }

                    Toggle("Auto-tune on lock", isOn: Binding(get: { model.autoTuneOnLock }, set: { model.setAutoTuneOnLock($0) }))
                        .font(.subheadline)
                    Text("Once tiles have decoded for about a second: white balance is locked and exposure switches to 1/250 s with the ISO matched to the current brightness. Focus always stays automatic. If nothing decodes for 1.5 s, both go back to automatic.")
                        .font(.caption2)
                        .foregroundStyle(.secondary)

                    SectionLabel(text: "Exposure")
                    Picker("Exposure", selection: Binding(get: { controls.exposure }, set: { setExposure($0) })) {
                        Text("Auto").tag(ExposureSetting.auto)
                        Text("Manual").tag(ExposureSetting.manual)
                    }
                    .pickerStyle(.segmented)
                    .disabled(!caps.supportsCustomExposure)
                    if controls.exposure == .manual {
                        HStack(spacing: 6) {
                            ForEach(CameraControls.shutterPresets, id: \.self) { denominator in
                                let selected = abs(controls.shutterSeconds - 1.0 / Double(denominator)) < 1e-6
                                Button("1/\(denominator)") {
                                    // Classic manual control: the ISO stays where it is.
                                    model.send(.exposureManual(shutterSeconds: 1.0 / Double(denominator), iso: controls.iso))
                                }
                                .buttonStyle(.bordered)
                                .tint(selected ? .accentColor : .secondary)
                                .controlSize(.small)
                                .disabled(1.0 / Double(denominator) < caps.minExposureSeconds - 1e-9)
                            }
                        }
                        HStack {
                            Text("ISO")
                            Slider(value: Binding(get: { clampedISO }, set: { model.setISOFromSlider($0) }),
                                   in: isoRange)
                            Text(String(format: "%.0f", controls.iso))
                                .monospacedDigit()
                                .frame(width: 44, alignment: .trailing)
                        }
                        .font(.caption)
                        Text("Shutter \(Format.shutter(controls.shutterSeconds)) · ISO range \(String(format: "%.0f–%.0f", caps.minISO, caps.maxISO))")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    } else {
                        Text("Auto: \(Format.shutter(model.live.exposureSeconds)), ISO \(String(format: "%.0f", model.live.iso))")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }

                    SectionLabel(text: "Focus")
                    Picker("Focus", selection: Binding(get: { controls.focus }, set: { setFocus($0) })) {
                        Text("Auto").tag(FocusSetting.continuous)
                        Text("Lock").tag(FocusSetting.locked)
                        Text("Manual").tag(FocusSetting.manual)
                    }
                    .pickerStyle(.segmented)
                    .disabled(!caps.supportsFocusLock && !caps.supportsLensPosition)
                    if controls.focus == .manual {
                        HStack {
                            Text("Near")
                            Slider(value: Binding(get: { controls.lensPosition }, set: { model.setLensPositionFromSlider($0) }), in: 0...1)
                            Text("Far")
                        }
                        .font(.caption)
                    }
                    Text(focusDetail)
                        .font(.caption2)
                        .foregroundStyle(.secondary)

                    SectionLabel(text: "White balance")
                    Picker("White balance", selection: Binding(get: { controls.whiteBalanceLocked }, set: { model.send($0 ? .whiteBalanceLock : .whiteBalanceAuto) })) {
                        Text("Auto").tag(false)
                        Text("Lock current").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .disabled(!caps.supportsWhiteBalanceLock)

                    if caps.supportsGeometricDistortionCorrection {
                        Toggle("Geometric distortion correction", isOn: Binding(get: { controls.geometricDistortionCorrection }, set: { model.send(.geometricDistortionCorrection($0)) }))
                            .font(.subheadline)
                    }

                    SectionLabel(text: "Decoder")
                    Toggle("Cell-grid equaliser", isOn: Binding(get: { model.equalize }, set: { model.setEqualize($0) }))
                        .font(.subheadline)
                    Text("Changing this restarts the decoder and any transfer in progress.")
                        .font(.caption2)
                        .foregroundStyle(.secondary)

                    Button("Everything back to auto") {
                        model.send(.allAuto)
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(model.cameraState != .running)

                    if let note = model.controlsNote {
                        Text(note)
                            .font(.caption2)
                            .foregroundStyle(.yellow)
                    }
                }
            }
            .scrollIndicators(.hidden)
        }
    }

    private var isoRange: ClosedRange<Float> {
        let caps = model.capabilities
        return caps.maxISO > caps.minISO ? caps.minISO...caps.maxISO : 0...1
    }

    private var clampedISO: Float {
        min(max(model.controls.iso, isoRange.lowerBound), isoRange.upperBound)
    }

    private var focusDetail: String {
        var parts = [String(format: "Lens position %.3f", model.live.lensPosition)]
        if model.live.isAdjustingFocus {
            parts.append("focusing")
        }
        if let mm = model.capabilities.minimumFocusDistanceMM {
            parts.append("minimum focus distance \(mm) mm")
        } else {
            parts.append("minimum focus distance not reported")
        }
        return parts.joined(separator: " · ")
    }

    private func setExposure(_ setting: ExposureSetting) {
        switch setting {
        case .auto: model.send(.exposureAuto)
        case .manual: model.send(.exposureManual(shutterSeconds: CameraControls.autoTuneShutterSeconds, iso: nil))
        }
    }

    private func setFocus(_ setting: FocusSetting) {
        switch setting {
        case .continuous: model.send(.focusContinuous)
        case .locked: model.send(.focusLockCurrent)
        case .manual: model.setLensPositionFromSlider(model.live.lensPosition)
        }
    }
}
