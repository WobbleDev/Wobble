// Throwaway check for the Wobble app lock tickets. Not part of the app.
//
// It answers two questions on a Mac with Touch ID, for a program signed by nobody
// (ad-hoc, as the released app will be):
//   1. Can it ask Touch ID for a yes or no?
//   2. Can it keep a key in the Mac's security chip, saved as a file, that only works
//      after a touch?
//
// It asks for your fingerprint twice. It uses a made-up secret, writes only to a
// temporary folder that it removes, and touches no Keychain, network or Wobble data.

import CryptoKit
import Foundation
import LocalAuthentication
import Security

var failures = 0

func report(_ name: String, _ passed: Bool, _ detail: String = "") {
    print("\(passed ? "PASS" : "FAIL")  \(name)\(detail.isEmpty ? "" : "  [\(detail)]")")
    if !passed { failures += 1 }
}

func describe(_ error: Error?) -> String {
    guard let error = error as NSError? else { return "" }
    return "\(error.domain) \(error.code): \(error.localizedDescription)"
}

/// A context that never reuses an earlier touch and offers no password button.
func freshContext(_ reason: String) -> LAContext {
    let context = LAContext()
    context.localizedReason = reason
    context.localizedFallbackTitle = ""
    context.touchIDAuthenticationAllowableReuseDuration = 0
    return context
}

func checkYesOrNo() {
    print("\nCheck 1 of 2: a yes or no question. Touch the sensor when asked.")
    let reason = "answer a test question for Wobble"
    let context = freshContext(reason)
    var unavailable: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &unavailable)
    else {
        report("Touch ID is available", false, describe(unavailable))
        return
    }
    report(
        "the Touch ID settings are kept",
        context.localizedFallbackTitle == ""
            && context.touchIDAuthenticationAllowableReuseDuration == 0)

    let done = DispatchSemaphore(value: 0)
    var passed = false
    var failure: Error?
    context.evaluatePolicy(
        .deviceOwnerAuthenticationWithBiometrics, localizedReason: reason
    ) { ok, error in
        passed = ok
        failure = error
        done.signal()
    }
    done.wait()
    report("Touch ID said yes", passed, describe(failure))
}

func sharedKey(_ secret: SharedSecret) -> SymmetricKey {
    secret.hkdfDerivedSymmetricKey(
        using: SHA256.self, salt: Data(), sharedInfo: Data("wobble-probe".utf8),
        outputByteCount: 32)
}

func checkSecurityChip() throws {
    print("\nCheck 2 of 2: a key in the security chip, saved as a file.")
    guard SecureEnclave.isAvailable else {
        report("this Mac has a security chip", false)
        return
    }

    var accessError: Unmanaged<CFError>?
    guard
        let access = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryAny], &accessError)
    else {
        report("make the Touch ID rule", false, describe(accessError?.takeRetainedValue()))
        return
    }

    let folder = FileManager.default.temporaryDirectory
        .appendingPathComponent("wobble-probe-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: folder) }
    let keyFile = folder.appendingPathComponent("key")

    let created = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access)
    try created.dataRepresentation.write(to: keyFile)
    report("make a chip key with no Apple account", true)

    // Sealing needs only the public half, so it must not ask for a touch.
    let secret = Data("made-up probe secret".utf8)
    let once = P256.KeyAgreement.PrivateKey()
    let sealing = sharedKey(try once.sharedSecretFromKeyAgreement(with: created.publicKey))
    guard let sealed = try AES.GCM.seal(secret, using: sealing).combined else {
        report("seal the made-up secret", false)
        return
    }

    let silent = freshContext("this must not be shown")
    silent.interactionNotAllowed = true
    do {
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(
            dataRepresentation: Data(contentsOf: keyFile), authenticationContext: silent)
        _ = try key.sharedSecretFromKeyAgreement(with: once.publicKey)
        report("the key refuses to work without a touch", false)
    } catch {
        report("the key refuses to work without a touch", true, describe(error))
    }

    print("Touch the sensor when asked.")
    let loaded = try SecureEnclave.P256.KeyAgreement.PrivateKey(
        dataRepresentation: Data(contentsOf: keyFile),
        authenticationContext: freshContext("open a made-up secret for Wobble"))
    let opening = sharedKey(try loaded.sharedSecretFromKeyAgreement(with: once.publicKey))
    let opened = try AES.GCM.open(AES.GCM.SealedBox(combined: sealed), using: opening)
    report("the saved key opened the secret after a touch", opened == secret)
}

checkYesOrNo()
do {
    try checkSecurityChip()
} catch {
    report("security chip check", false, describe(error))
}
print(failures == 0 ? "\nAll checks passed." : "\n\(failures) check(s) failed. Send these lines back.")
exit(failures == 0 ? 0 : 1)
