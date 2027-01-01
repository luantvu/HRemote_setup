//! Nhờ Windows xét chứng chỉ HTTPS, đúng như Edge và bản Go trước đây: kho chứng chỉ gốc của
//! máy, có tự tải gốc còn thiếu. Không hỏi danh sách thu hồi, vì máy chặn địa chỉ của danh
//! sách đó sẽ không nối được với máy của chính người dùng.

use super::os::*;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, Error, OtherError, SignatureScheme};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Cryptography::*;

#[derive(Debug)]
struct WindowsTrust(Arc<CryptoProvider>);

pub fn cert_verifier(p: &Arc<CryptoProvider>) -> Result<Arc<dyn ServerCertVerifier>, Error> {
    Ok(Arc::new(WindowsTrust(p.clone())))
}

struct Store(HCERTSTORE);
struct Leaf(*mut CERT_CONTEXT);
struct Chain(*mut CERT_CHAIN_CONTEXT);

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}
impl Drop for Leaf {
    fn drop(&mut self) {
        unsafe { CertFreeCertificateContext(self.0) };
    }
}
impl Drop for Chain {
    fn drop(&mut self) {
        unsafe { CertFreeCertificateChain(self.0) };
    }
}

fn fault(code: u32) -> CertificateError {
    match code as i32 {
        CERT_E_EXPIRED => CertificateError::Expired,
        CERT_E_CN_NO_MATCH => CertificateError::NotValidForName,
        CERT_E_UNTRUSTEDROOT | CERT_E_CHAINING => CertificateError::UnknownIssuer,
        CERT_E_WRONG_USAGE => CertificateError::InvalidPurpose,
        _ => CertificateError::Other(OtherError(Arc::new(win_err(code)))),
    }
}

/// Ok khi Windows tin chuỗi chứng chỉ và nó đúng là của máy host.
fn check(end: &CertificateDer, more: &[CertificateDer], host: &str) -> Result<(), CertificateError> {
    const KIND: u32 = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;
    let why = || fault(code());
    unsafe {
        let store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG, null());
        if store.is_null() {
            return Err(why());
        }
        let store = Store(store);
        let add = |c: &CertificateDer| {
            let mut made = null_mut();
            let ok = CertAddEncodedCertificateToStore(store.0, KIND, c.as_ptr(), c.len() as u32, CERT_STORE_ADD_ALWAYS, &mut made);
            if ok == 0 || made.is_null() { None } else { Some(Leaf(made)) }
        };
        let leaf = add(end).ok_or(CertificateError::BadEncoding)?;
        for c in more {
            add(c); // tờ hỏng thì bỏ, thiếu nó Windows sẽ tự báo chuỗi không đủ
        }
        let mut usage = [szOID_PKIX_KP_SERVER_AUTH as *mut u8];
        let mut ask: CERT_CHAIN_PARA = std::mem::zeroed();
        ask.cbSize = size_of::<CERT_CHAIN_PARA>() as u32;
        ask.RequestedUsage.dwType = USAGE_MATCH_TYPE_OR;
        ask.RequestedUsage.Usage = CTL_USAGE { cUsageIdentifier: 1, rgpszUsageIdentifier: usage.as_mut_ptr() };
        let mut chain = null_mut();
        if CertGetCertificateChain(null_mut(), leaf.0, null(), store.0, &ask, 0, null(), &mut chain) == 0 {
            return Err(why());
        }
        let chain = Chain(chain);
        let mut name = wide(host);
        let mut tls: HTTPSPolicyCallbackData = std::mem::zeroed();
        tls.Anonymous.cbSize = size_of::<HTTPSPolicyCallbackData>() as u32;
        tls.dwAuthType = AUTHTYPE_SERVER;
        tls.pwszServerName = name.as_mut_ptr();
        let mut para: CERT_CHAIN_POLICY_PARA = std::mem::zeroed();
        para.cbSize = size_of::<CERT_CHAIN_POLICY_PARA>() as u32;
        para.pvExtraPolicyPara = &mut tls as *mut _ as *mut _;
        let mut said: CERT_CHAIN_POLICY_STATUS = std::mem::zeroed();
        said.cbSize = size_of::<CERT_CHAIN_POLICY_STATUS>() as u32;
        if CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain.0, &para, &mut said) == 0 {
            return Err(why());
        }
        if said.dwError != 0 {
            return Err(fault(said.dwError));
        }
        match (*chain.0).TrustStatus.dwErrorStatus {
            0 => Ok(()),
            _ => Err(CertificateError::UnknownIssuer),
        }
    }
}

impl ServerCertVerifier for WindowsTrust {
    fn verify_server_cert(&self, end: &CertificateDer, more: &[CertificateDer], name: &ServerName, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        check(end, more, &name.to_str()).map_err(Error::InvalidCertificate)?;
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer, s: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, s, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer, s: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, s, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
