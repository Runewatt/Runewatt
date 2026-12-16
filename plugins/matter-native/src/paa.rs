//! Production Product Attestation Authority roots.
//!
//! The DER files in `paa/production` are connectedhomeip's mirror of the
//! roots approved on the CSA Distributed Compliance Ledger, copied unchanged
//! from `credentials/production/paa-root-certs` at commit
//! `94a754b8a8329a6526690afacc40e19e526cb9c0` (2026-12-16; Apache-2.0,
//! Project CHIP Authors). Each file matched its git blob hash when copied;
//! `paa/production/SHA256SUMS` records their SHA-256. Refresh them from the
//! same path, never from the development roots beside it.

/// Every production PAA, DER-encoded.
pub const PRODUCTION_PAAS: &[&[u8]] = &[
    include_bytes!("../paa/production/dcld_mirror_CN_70mai_Matter_PAA_vid_0x140B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_ACK_PAA_vid_0x137A_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Anker_Innovations_Matter_PAA_vid_0x1533_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Aqara_Matter_PAA_01_O_Lumi_United_Technology_Co__Ltd_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Basics_PAA_vid_0x137B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_BouffaloLab_Matter_PAA_vid_0x130D_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_CableLabs_Matter_PAA_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_CommScope_Technologies_LLC_Matter_PAA_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Coolkit_Matter_PAA_vid_0x1286_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Cybertrust_Matter_PAA_G1_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_DSC_Matter_PAA_O_Dream_Security_Co__Ltd_C_KR_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_DigiCert_Root_CA_for_MATTER_PKI_G1_O_DigiCert__Inc_C_US_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Dooya_Matter_PAA_vid_0x1365_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Ecovacs_Matter_PAA_CN_O_ECOVACS_IOT_vid_0x1405_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Ecovacs_Matter_PAA_O_ECOVACS_IOT_vid_0x1405_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Energy_Magic_Cube_Matter_PAA_001_vid_0x1462_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Espressif_Matter_Open_PAA_O_Espressif_Systems_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Espressif_Matter_PAA_O_Espressif_Systems_vid_0x131B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Feit_Electric_PAA_vid_0x1423_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Freedompro_vid_0x1411_vid_0x1411_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_HOPERF_Matter_PAA_01_vid_0x1470_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_HooRii_Matter_PAA_G1_vid_0x1351_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_HuaCheng_vid_0x1517_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_IKEA_of_Sweden_Matter_PAA_G1_vid_0x117C_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Kasa_Matter_PAA_vid_0x1391_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Kudelski_Matter_PAA_01_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Kwikset_Matter_PAA_O_Kwikset_vid_0x1421_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_LEEDARSON-MATTER-PAA_vid_0x1168_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_LEEDARSON-MATTER-PAA_vid_0x1168_2.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Legrand_Group_Matter_PAA_vid_0x1021_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Leviton_PAA_vid_0x109B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Longanlink_Matter_PAA_01_vid_0x131F_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Matter_PAA_1_O_ubisys_technologies_GmbH_vid_0x10F2_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Matter_PAA_2_O_Google_C_US_vid_0x6006_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Matter_Signify_PAA_1_vid_0x100B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Matter_Uascent_PAA_0x1400_vid_0x1400_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Meross_Matter_PAA_vid_0x1345_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Midea_Group_Matter_PAA_G1_Prod_vid_0x118C_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Nexus_Matter_PAA_G1_O_Technology_Nexus_SBS_AB_C_SE_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_PanKorePAA_O_PanKore_vid_0x1316_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Phaten_Matter_PAA_vid_0x1404_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_PhotonSail_Matter_PAA_vid_0x140D_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Prime_PAA_vid_0x1381_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Qianyan_Matter_PAA_vid_0x1387_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Quectel_Matter_PAA_vid_0x1410_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Rafael_Matter_PAA_vid_0x1346_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Resideo_Matter_PAA_vid_0x131A_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_SSLcom_Matter_ECC_Root_CA_2025_O_SSL_Corporation_C_US_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_STMicroelectronics_Matter_PAA_01_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Safemo_Matter_PAA_vid_0x1506_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Schneider_Electric_Matter_PAA_01_vid_0x105E_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Sengled_Matter_PAA_vid_0x1160_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Sercomm-Matter-PAA-01_vid_0x1131_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Siterwell_Matter_PAA_vid_0x1280_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Snowball_Matter_PAA_01_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_StrongKey_Matter_G1_PAA_O_StrongKey_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_SwitchBot_Matter_PAA_vid_0x1397_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_TP-Link_Matter_PAA_vid_0x1188_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Tapo_Matter_PAA_vid_0x1392_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_TrustAsia_Matter_PAA_O_TrustAsia_Technologies__Inc_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Tuya_Global_Matter_PAA_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Tuya_Matter_PAA_vid_0x125D_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_U-tec_Group_Matter_PAA_vid_0x147F_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_UEI_Development_PAA_vid_0x10EE_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_WISeKey_OISTE_Matter_PAA_GA_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_XFN_Matter_PAA_VID_vid_0x111D_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Xiaomi_Mijia_Matter_PAA_vid_0x126E_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_Yeelight_Matter_PAA_vid_0x1312_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_heiman_Matter_Protocol_PAA_vid_0x120B_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_iRobot_Main-Net_PAA_vid_0x1516_1.der"),
    include_bytes!("../paa/production/dcld_mirror_CN_paa-prodpuzllabscom_O_PuzL_Labs_LLC_vid_0x149D_1.der"),
    include_bytes!("../paa/production/dcld_mirror_SERIALNUMBER_63709330400004_CN_NXP_Matter_PAA_G2_1.der"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attest::signed_by;
    use rs_matter::attest::trust_store::{AttestationTrustStore, KeyId};
    use rs_matter::cert::x509::cert::PaaCert;
    use rs_matter::crypto::test_only_crypto;

    /// Each root is a Matter PAA that signed itself, findable by its key id.
    #[test]
    fn every_production_root_is_a_self_signed_paa() {
        let crypto = test_only_crypto();
        assert!(PRODUCTION_PAAS.len() >= 70);
        for der in PRODUCTION_PAAS {
            let paa = PaaCert::new(der).expect("parses as a PAA");
            let skid: KeyId = paa.subject_key_id().unwrap().try_into().unwrap();
            signed_by(&crypto, der, paa.public_key().unwrap()).expect("self-signed");
            assert_eq!(PRODUCTION_PAAS.paa(&skid).ok(), Some(*der));
        }
    }
}
