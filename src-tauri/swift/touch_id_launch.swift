// macOS-only Secure Enclave bridge for Touch ID unlock right after launch (#703).
//
// Seals the passphrase with a one-time P-256 ECDH key agreement against a
// Secure Enclave private key created with `.privateKeyUsage` and `.biometryAny`
// (accessible only when unlocked, on this device), HKDF-SHA256, and AES-GCM.
// No Keychain is used.

import CryptoKit
import CryptoTokenKit
import Darwin
import Foundation
import LocalAuthentication
import Security

private let statusOk: Int32 = 0
private let statusCancelled: Int32 = 1
private let statusFailed: Int32 = 2
private let statusLockout: Int32 = 3
private let statusCorruptOrRejected: Int32 = 4
private let statusUnavailable: Int32 = 5

private let hkdfInfo = Data("wobble-touch-id-launch-v1".utf8)

private func errorChain(_ error: Error?) -> [NSError] {
    var found: [NSError] = []
    var next = error as NSError?
    while let current = next, found.count < 6 {
        found.append(current)
        next = current.userInfo[NSUnderlyingErrorKey] as? NSError
    }
    return found
}

private func classifyError(_ error: Error?) -> Int32 {
    let chain = errorChain(error)
    for item in chain {
        if item.domain == LAErrorDomain {
            switch item.code {
            case LAError.Code.userCancel.rawValue,
                LAError.Code.userFallback.rawValue,
                LAError.Code.systemCancel.rawValue,
                LAError.Code.appCancel.rawValue:
                return statusCancelled
            case LAError.Code.authenticationFailed.rawValue:
                return statusFailed
            case LAError.Code.biometryLockout.rawValue:
                return statusLockout
            case LAError.Code.biometryNotAvailable.rawValue,
                LAError.Code.biometryNotEnrolled.rawValue,
                LAError.Code.passcodeNotSet.rawValue,
                LAError.Code.notInteractive.rawValue:
                return statusUnavailable
            default:
                break
            }
        }
        if item.domain == NSOSStatusErrorDomain {
            if item.code == Int(errSecUserCanceled) {
                return statusCancelled
            }
            if item.code == Int(errSecInteractionNotAllowed) {
                return statusUnavailable
            }
        }
        if item.domain == TKErrorDomain {
            if item.code == TKError.Code.canceledByUser.rawValue {
                return statusCancelled
            }
            if item.code == TKError.Code.authenticationFailed.rawValue {
                return statusFailed
            }
        }
    }
    return statusCorruptOrRejected
}

private func deriveSymmetricKey(_ secret: SharedSecret) -> SymmetricKey {
    secret.hkdfDerivedSymmetricKey(
        using: SHA256.self,
        salt: Data(),
        sharedInfo: hkdfInfo,
        outputByteCount: 32
    )
}

private func copyToHeap(_ data: Data) -> (UnsafeMutablePointer<UInt8>?, Int) {
    let count = data.count
    guard count > 0 else { return (nil, 0) }
    guard let raw = malloc(count) else { return (nil, 0) }
    let ptr = raw.assumingMemoryBound(to: UInt8.self)
    data.copyBytes(to: ptr, count: count)
    return (ptr, count)
}

@_cdecl("wobble_se_free")
public func wobbleSeFree(_ ptr: UnsafeMutablePointer<UInt8>?, _ len: Int) {
    guard let ptr else { return }
    if len > 0 {
        _ = memset_s(ptr, len, 0, len)
    }
    free(ptr)
}

@_cdecl("wobble_se_is_available")
public func wobbleSeIsAvailable() -> Bool {
    guard SecureEnclave.isAvailable else { return false }
    let context = LAContext()
    context.localizedFallbackTitle = ""
    context.touchIDAuthenticationAllowableReuseDuration = 0
    guard
        context.localizedFallbackTitle == ""
            && context.touchIDAuthenticationAllowableReuseDuration == 0
    else {
        context.invalidate()
        return false
    }
    var err: NSError?
    let can = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err)
    context.invalidate()
    return can
}

@_cdecl("wobble_se_seal")
public func wobbleSeSeal(
    _ secretPtr: UnsafePointer<UInt8>?,
    _ secretLen: Int,
    _ outKeyPtr: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>?,
    _ outKeyLen: UnsafeMutablePointer<Int>?,
    _ outEphemPtr: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>?,
    _ outEphemLen: UnsafeMutablePointer<Int>?,
    _ outSealedPtr: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>?,
    _ outSealedLen: UnsafeMutablePointer<Int>?
) -> Int32 {
    guard
        let secretPtr,
        secretLen > 0,
        let outKeyPtr,
        let outKeyLen,
        let outEphemPtr,
        let outEphemLen,
        let outSealedPtr,
        let outSealedLen,
        SecureEnclave.isAvailable
    else {
        return statusUnavailable
    }

    var accessError: Unmanaged<CFError>?
    guard
        let access = SecAccessControlCreateWithFlags(
            nil,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryAny],
            &accessError
        )
    else {
        return statusUnavailable
    }

    do {
        let chipKey = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access)
        let ephemeral = P256.KeyAgreement.PrivateKey()
        let shared = try ephemeral.sharedSecretFromKeyAgreement(with: chipKey.publicKey)
        let symmetric = deriveSymmetricKey(shared)
        var secretData = Data(bytes: secretPtr, count: secretLen)
        defer {
            secretData.withUnsafeMutableBytes { buf in
                if let base = buf.baseAddress, buf.count > 0 {
                    _ = memset_s(base, buf.count, 0, buf.count)
                }
            }
        }
        guard let sealed = try AES.GCM.seal(secretData, using: symmetric).combined else {
            return statusUnavailable
        }

        let keyRep = chipKey.dataRepresentation
        let ephemPub = ephemeral.publicKey.x963Representation

        let (kPtr, kLen) = copyToHeap(keyRep)
        let (ePtr, eLen) = copyToHeap(ephemPub)
        let (sPtr, sLen) = copyToHeap(sealed)
        guard kPtr != nil, ePtr != nil, sPtr != nil else {
            wobbleSeFree(kPtr, kLen)
            wobbleSeFree(ePtr, eLen)
            wobbleSeFree(sPtr, sLen)
            return statusUnavailable
        }

        outKeyPtr.pointee = kPtr
        outKeyLen.pointee = kLen
        outEphemPtr.pointee = ePtr
        outEphemLen.pointee = eLen
        outSealedPtr.pointee = sPtr
        outSealedLen.pointee = sLen
        return statusOk
    } catch {
        return classifyError(error)
    }
}

@_cdecl("wobble_se_open")
public func wobbleSeOpen(
    _ keyPtr: UnsafePointer<UInt8>?,
    _ keyLen: Int,
    _ ephemPtr: UnsafePointer<UInt8>?,
    _ ephemLen: Int,
    _ sealedPtr: UnsafePointer<UInt8>?,
    _ sealedLen: Int,
    _ reasonPtr: UnsafePointer<UInt8>?,
    _ reasonLen: Int,
    _ outSecretPtr: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>?,
    _ outSecretLen: UnsafeMutablePointer<Int>?
) -> Int32 {
    guard
        let keyPtr, keyLen > 0,
        let ephemPtr, ephemLen > 0,
        let sealedPtr, sealedLen > 0,
        let outSecretPtr,
        let outSecretLen,
        SecureEnclave.isAvailable
    else {
        return statusUnavailable
    }

    let reason: String
    if let reasonPtr, reasonLen > 0,
        let parsed = String(bytes: UnsafeBufferPointer(start: reasonPtr, count: reasonLen), encoding: .utf8),
        !parsed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    {
        reason = parsed
    } else {
        reason = "Unlock Wobble"
    }

    let context = LAContext()
    defer { context.invalidate() }
    context.localizedReason = reason
    context.localizedFallbackTitle = ""
    context.touchIDAuthenticationAllowableReuseDuration = 0
    guard
        context.localizedFallbackTitle == ""
            && context.touchIDAuthenticationAllowableReuseDuration == 0
    else {
        return statusUnavailable
    }

    var canError: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &canError)
    else {
        return classifyError(canError)
    }

    let keyData = Data(bytes: keyPtr, count: keyLen)
    let ephemData = Data(bytes: ephemPtr, count: ephemLen)
    let sealedData = Data(bytes: sealedPtr, count: sealedLen)

    do {
        let chipKey = try SecureEnclave.P256.KeyAgreement.PrivateKey(
            dataRepresentation: keyData,
            authenticationContext: context
        )
        let ephemPub = try P256.KeyAgreement.PublicKey(x963Representation: ephemData)
        let shared = try chipKey.sharedSecretFromKeyAgreement(with: ephemPub)
        let symmetric = deriveSymmetricKey(shared)
        var opened = try AES.GCM.open(AES.GCM.SealedBox(combined: sealedData), using: symmetric)
        defer {
            opened.withUnsafeMutableBytes { buf in
                if let base = buf.baseAddress, buf.count > 0 {
                    _ = memset_s(base, buf.count, 0, buf.count)
                }
            }
        }
        let (ptr, len) = copyToHeap(opened)
        guard ptr != nil else { return statusUnavailable }
        outSecretPtr.pointee = ptr
        outSecretLen.pointee = len
        return statusOk
    } catch {
        return classifyError(error)
    }
}
