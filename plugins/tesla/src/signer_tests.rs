//! Checked against the test vectors in vehicle-command's `pkg/protocol/protocol.md`, plus the
//! HMAC and detached variants of its AES-GCM example worked out from the same inputs.
use super::*;

fn h(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

const VIN: &str = "5YJ30123456789ABC";
const CLIENT: &str = "2538CDC29A97C19C1E99A637D6CF4F8C970C118B56EDE1E6323E6D162C4B30DB";
const VEHICLE: &str = "344EE5B466A7CF1EEB12B6F50331DB2E5EC5834EF5F4BEFCFD8CBE55C2528D70";
const VEHICLE_PUBLIC: &str = "04c7a1f47138486aa4729971494878d33b1a24e39571f748a6e16c5955b3d877d3a6aaa0e955166474af5d32c410f439a2234137ad1bb085fd4e8813c958f11d97";
const UUID: &str = "1588d5a30eabc6f8fc9a951b11f6fd11";
const SESSION_INFO: &str = "0806124104c7a1f47138486aa4729971494878d33b1a24e39571f748a6e16c5955b3d877d3a6aaa0e955166474af5d32c410f439a2234137ad1bb085fd4e8813c958f11d971a104c463f9cc0d3d26906e982ed224adde6255a0a0000";
const SESSION_INFO_TAG: &str = "996c1fe38331be138f8039c194b14db2198846ed7d8251e6749284d7b32ea002";
const EPOCH: &str = "4c463f9cc0d3d26906e982ed224adde6";
const NONCE: &str = "dbf79447fa156674dae1caed";

fn client() -> Key {
    Key::from_bytes(&h(CLIENT)).unwrap()
}

fn handshake_answer() -> Answer {
    Answer {
        from_domain: DOMAIN_INFOTAINMENT,
        session_info: Some(h(SESSION_INFO)),
        session_info_tag: Some(h(SESSION_INFO_TAG)),
        ..Answer::default()
    }
}

/// The session from the handshake vector, with the car's clock at 2650 s at time 10 000 000 ms.
fn session() -> Session {
    Session::establish(&client(), VIN, DOMAIN_INFOTAINMENT, &h(UUID), &handshake_answer(), 10_000_000).unwrap()
}

/// Signing at this time gives `expires_at` 2655, as in the vectors (5 s instead of our 15).
const SIGN_AT: u64 = 10_000_000 - (LIFETIME_MS - 5_000);

#[test]
fn derives_the_session_keys() {
    let k = client().session_key(&h(VEHICLE_PUBLIC)).unwrap();
    assert_eq!(k.to_vec(), h("1b2fce19967b79db696f909cff89ea9a"));
    assert_eq!(
        hmac(&k, &[b"session info"]).to_vec(),
        h("fceb679ee7bca756fcd441bf238bf2f338629b41d9eb9c67be1b32c9672ce300")
    );
    // Both sides agree.
    let vehicle = Key::from_bytes(&h(VEHICLE)).unwrap();
    assert_eq!(vehicle.public(), h(VEHICLE_PUBLIC));
    assert_eq!(vehicle.session_key(&client().public()).unwrap(), k);
    assert_eq!(
        client().public(),
        h(
            "04b2b6bc68c2da0665ce656815594996c62394edd8bea905fe781a754fe6a845a714330902f225e9269d466e05b349981fda9d85cc23c6fb444aa73b629105dc6e"
        )
    );
}

#[test]
fn a_short_shared_secret_keeps_its_leading_zero() {
    let mut scalar = [0u8; 32];
    scalar[30] = 0x01;
    scalar[31] = 0x3f;
    let key = Key::from_bytes(&scalar).unwrap();
    let peer = h(
        "04c4ff45b968e87469af648ed34c34a934d74a1d76f272d153fc81114ddfecc178f688e62bec19c9b144e9415361fa4fecab5ded4336336b9751c9a78ffa270fae",
    );
    assert_eq!(key.session_key(&peer).unwrap().to_vec(), h("084d30f8ae9dd9dbdf48cbc5fdb8af85"));
}

#[test]
fn the_metadata_checksum_matches() {
    let mut m = Meta::default();
    m.add(TAG_SIGNATURE_TYPE, &[SIG_AES_GCM_PERSONALIZED]);
    m.add(TAG_DOMAIN, &[DOMAIN_VCSEC]);
    m.add(TAG_PERSONALIZATION, b"testVIN");
    m.add(TAG_EPOCH, &h("aada928a4f215f55f9e6e45e66b6521e"));
    m.add_u32(TAG_EXPIRES_AT, 0x0e74);
    m.add_u32(TAG_COUNTER, 0x053a);
    assert_eq!(Sha256::digest(m.end()).to_vec(), h("abab04d804499813382efd74a06791ce2de777439603246dfbaa8392ca05868e"));
}

#[test]
fn checks_the_session_state_and_its_tag() {
    let info = parse_info(&h(SESSION_INFO)).unwrap();
    assert_eq!(info.counter, 6);
    assert_eq!(info.clock_time, 2650);
    assert_eq!(info.epoch.to_vec(), h(EPOCH));
    assert_eq!(info.public_key, h(VEHICLE_PUBLIC));
    let k = client().session_key(&info.public_key).unwrap();
    assert_eq!(session_info_tag(&k, VIN, &h(UUID), &h(SESSION_INFO)).to_vec(), h(SESSION_INFO_TAG));

    let s = session();
    assert_eq!(s.counter, 6);
    // Another request's uuid, another car, or a changed byte all fail.
    let mut other = h(UUID);
    other[0] ^= 1;
    assert!(Session::establish(&client(), VIN, 3, &other, &handshake_answer(), 0).is_err());
    assert!(Session::establish(&client(), "5YJ30123456789ABD", 3, &h(UUID), &handshake_answer(), 0).is_err());
    let mut bad = handshake_answer();
    bad.session_info_tag.as_mut().unwrap()[5] ^= 1;
    assert!(Session::establish(&client(), VIN, 3, &h(UUID), &bad, 0).is_err());
    let mut none = handshake_answer();
    none.session_info_tag = None;
    assert!(Session::establish(&client(), VIN, 3, &h(UUID), &none, 0).is_err());
}

#[test]
fn hmac_signing_matches_the_worked_vector() {
    let mut s = session();
    let payload = h("120452020801");
    let signed = s.sign_hmac(&payload, &[1; 16], &[2; 16], SIGN_AT);
    assert_eq!(s.counter, 7);
    let tag = h("f3c24554a00e42160e6acef6dd4f1c8ef9c30ed6391ec818d75663bee00a47f0");
    let mut hash = vec![SIG_HMAC_PERSONALIZED];
    hash.extend_from_slice(&tag);
    assert_eq!(signed.request_hash, hash);

    // The envelope carries the payload in plain text and the tag with its metadata.
    let f = pb::fields(&signed.message).unwrap();
    assert_eq!(pb::get(&f, 10).and_then(Val::bytes), Some(&payload[..]));
    assert_eq!(pb::get(&f, 52).and_then(Val::int), Some(2));
    assert_eq!(pb::get(&f, 51).and_then(Val::bytes), Some(&[1u8; 16][..]));
    let to = pb::fields(pb::get(&f, 6).and_then(Val::bytes).unwrap()).unwrap();
    assert_eq!(pb::get(&to, 1).and_then(Val::int), Some(3));
    let sig = pb::fields(pb::get(&f, 13).and_then(Val::bytes).unwrap()).unwrap();
    let who = pb::fields(pb::get(&sig, 1).and_then(Val::bytes).unwrap()).unwrap();
    assert_eq!(pb::get(&who, 1).and_then(Val::bytes), Some(&client().public()[..]));
    let d = pb::fields(pb::get(&sig, 8).and_then(Val::bytes).unwrap()).unwrap();
    assert_eq!(pb::get(&d, 1).and_then(Val::bytes), Some(&h(EPOCH)[..]));
    assert_eq!(pb::get(&d, 2).and_then(Val::int), Some(7));
    assert_eq!(pb::get(&d, 3).and_then(Val::fixed32), Some(2655));
    assert_eq!(pb::get(&d, 4).and_then(Val::bytes), Some(&tag[..]));
}

#[test]
fn vcsec_answers_to_a_cut_tag() {
    let mut s = Session { domain: DOMAIN_VCSEC, ..session() };
    let signed = s.sign_hmac(&[0x10, 0x01], &[1; 16], &[2; 16], SIGN_AT);
    assert_eq!(signed.request_hash.len(), 17);
}

#[test]
fn detached_signing_matches_the_worked_vector() {
    let mut s = Session { detached: true, ..session() };
    let signed = s.sign(&h("120452020801"), &[1; 16], &[2; 16], &h(NONCE).try_into().unwrap(), SIGN_AT);
    let f = pb::fields(&signed.message).unwrap();
    assert_eq!(pb::get(&f, 10).and_then(Val::bytes), Some(&h("2206")[..]));
    let sig = pb::fields(pb::get(&f, 13).and_then(Val::bytes).unwrap()).unwrap();
    let d = pb::fields(pb::get(&sig, 10).and_then(Val::bytes).unwrap()).unwrap();
    let tag = h("31eadeb53dcae49f1b46daff5eec1aa5");
    assert_eq!(pb::get(&d, 1).and_then(Val::bytes), Some(&h(NONCE)[..]));
    assert_eq!(pb::get(&d, 2).and_then(Val::int), Some(7));
    assert_eq!(pb::get(&d, 3).and_then(Val::fixed32), Some(2655));
    assert_eq!(pb::get(&d, 4).and_then(Val::bytes), Some(&tag[..]));
    assert_eq!(pb::get(&d, 5).and_then(Val::bytes), Some(&h("12025200")[..]));
    let mut hash = vec![SIG_AES_GCM_DETACHED];
    hash.extend_from_slice(&tag);
    assert_eq!(signed.request_hash, hash);
}

#[test]
fn aes_gcm_matches_the_personalized_vector() {
    // The protocol description's own example (a mode this plugin doesn't send) checks the
    // AES-GCM and metadata pieces against Tesla's numbers directly.
    let s = session();
    let m = s.meta(SIG_AES_GCM_PERSONALIZED, 2655, 7, FLAG_ENCRYPT_RESPONSE);
    let aad = Sha256::digest(m.end());
    let (ct, tag) = seal(&s.k, &h(NONCE).try_into().unwrap(), &h("120452020801"), &aad);
    assert_eq!(ct, h("38038e8c0f2e"));
    assert_eq!(tag, h("c228e0ff64991481db3a7bbc133696c5"));
}

#[test]
fn splits_commands_for_detached_encryption() {
    assert_eq!(detach(DOMAIN_INFOTAINMENT, &h("120452020801")), Some((h("12025200"), &h("0801")[..])));
    // An empty command (honk) hides nothing but still splits.
    assert_eq!(detach(DOMAIN_INFOTAINMENT, &h("1203d20100")), Some((h("1203d20100"), &[][..])));
    // VCSEC closures split once; a lock (a plain number) can't.
    assert_eq!(detach(DOMAIN_VCSEC, &h("22022801")), Some((h("2200"), &h("2801")[..])));
    assert_eq!(detach(DOMAIN_VCSEC, &h("1001")), None);
    // Anything beside the one nested command can't either.
    assert_eq!(detach(DOMAIN_INFOTAINMENT, &h("1204520208010801")), None);
    // A detached session still signs a lock with an HMAC tag.
    let mut s = Session { detached: true, domain: DOMAIN_VCSEC, ..session() };
    let signed = s.sign(&[0x10, 0x01], &[1; 16], &[2; 16], &[0; 12], SIGN_AT);
    assert_eq!(signed.request_hash[0], SIG_HMAC_PERSONALIZED);
}

/// What a car would answer: its plaintext sealed for the request.
pub fn vehicle_answer(s: &Session, request_hash: &[u8], counter: u32, plain: &[u8], nonce: [u8; 12]) -> Answer {
    let flags = 0;
    let mut m = Meta::default();
    m.add(TAG_SIGNATURE_TYPE, &[SIG_AES_GCM_RESPONSE]);
    m.add(TAG_DOMAIN, &[s.domain]);
    m.add(TAG_PERSONALIZATION, s.vin.as_bytes());
    m.add_u32(TAG_COUNTER, counter);
    m.add_u32(TAG_FLAGS, flags);
    m.add(TAG_REQUEST_HASH, request_hash);
    m.add_u32(TAG_FAULT, 0);
    let aad = Sha256::digest(m.end());
    let (ct, tag) = seal(&s.k, &nonce, plain, &aad);
    Answer {
        from_domain: s.domain,
        payload: Some(ct),
        response: Some((nonce.to_vec(), counter, tag)),
        flags,
        ..Answer::default()
    }
}

#[test]
fn opens_the_answer_to_its_own_request_only() {
    let mut s = session();
    let signed = s.sign_hmac(&h("120452020801"), &[1; 16], &[2; 16], SIGN_AT);
    let plain = h("0a020800");
    let a = vehicle_answer(&s, &signed.request_hash, 3, &plain, [9; 12]);
    assert_eq!(s.open(&a, &signed.request_hash).unwrap(), plain);
    let other = s.sign_hmac(&h("120452020801"), &[1; 16], &[2; 16], SIGN_AT);
    assert!(s.open(&a, &other.request_hash).is_err());
    let mut tampered = a.clone();
    tampered.fault = 3;
    assert!(s.open(&tampered, &signed.request_hash).is_err());
    assert!(s.open(&Answer::default(), &signed.request_hash).is_err());
}

#[test]
fn parses_an_answer_envelope() {
    let msg = Msg::new()
        .msg(7, Msg::new().uint(1, 3))
        .bytes(10, &[1, 2])
        .msg(12, Msg::new().uint(1, 2).uint(2, 17))
        .msg(13, Msg::new().msg(9, Msg::new().bytes(1, &[7; 12]).uint(2, 4).bytes(3, &[8; 16])))
        .bytes(15, &h(SESSION_INFO))
        .bytes(50, &[5; 16])
        .uint(52, 0)
        .done();
    let a = parse_answer(&msg).unwrap();
    assert_eq!(a.from_domain, 3);
    assert_eq!(a.payload, Some(vec![1, 2]));
    assert_eq!((a.operation_status, a.fault), (2, 17));
    assert_eq!(a.response, Some((vec![7; 12], 4, vec![8; 16])));
    assert_eq!(a.request_uuid, vec![5; 16]);
    assert!(parse_answer(&[0x0a, 0x09]).is_none());
}

#[test]
fn takes_newer_session_state_only_when_signed_for_the_request() {
    let mut s = session();
    s.counter = 40;
    let vehicle = Key::from_bytes(&h(VEHICLE)).unwrap();
    let k = vehicle.session_key(&client().public()).unwrap();
    let info = Msg::new().uint(1, 90).bytes(2, &h(VEHICLE_PUBLIC)).bytes(3, &[3; 16]).fixed32(4, 100).done();
    let challenge = [4u8; 16];
    let tag = session_info_tag(&k, VIN, &challenge, &info).to_vec();
    let a = Answer { session_info: Some(info.clone()), session_info_tag: Some(tag.clone()), ..Answer::default() };
    assert!(!s.resync(&[5; 16], &a, 0), "signed for another request");
    assert!(s.resync(&challenge, &a, 200_000));
    assert_eq!(s.counter, 90);
    assert_eq!(s.epoch, [3; 16]);
    assert_eq!(s.expires_at(200_000), 100 + (LIFETIME_MS / 1000) as u32);
    // A lower counter never winds ours back.
    let info = Msg::new().uint(1, 2).bytes(2, &h(VEHICLE_PUBLIC)).bytes(3, &[3; 16]).fixed32(4, 200).done();
    let tag = session_info_tag(&k, VIN, &challenge, &info).to_vec();
    assert!(s.resync(
        &challenge,
        &Answer { session_info: Some(info), session_info_tag: Some(tag), ..Answer::default() },
        0
    ));
    assert_eq!(s.counter, 90);
}

#[test]
fn the_handshake_request_names_the_domain_and_key() {
    let r = session_request(DOMAIN_VCSEC, &client().public(), &[1; 16], &[2; 16]);
    let f = pb::fields(&r).unwrap();
    let to = pb::fields(pb::get(&f, 6).and_then(Val::bytes).unwrap()).unwrap();
    assert_eq!(pb::get(&to, 1).and_then(Val::int), Some(2));
    let req = pb::fields(pb::get(&f, 14).and_then(Val::bytes).unwrap()).unwrap();
    assert_eq!(pb::get(&req, 1).and_then(Val::bytes), Some(&client().public()[..]));
    assert_eq!(pb::get(&f, 51).and_then(Val::bytes), Some(&[1u8; 16][..]));
}
