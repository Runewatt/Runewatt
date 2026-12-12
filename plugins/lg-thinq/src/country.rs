// SPDX-FileCopyrightText: Copyright 2024 LG Electronics Inc.
// SPDX-License-Identifier: Apache-2.0
// Country routing adapted from pythinqconnect/thinqconnect/country.py at
// bfeb37f75ae001c231dbcde771e4152b30f82346. Modified by Runewatt contributors:
// converted the Python country/region mapping into a Rust fixed-host lookup.
// See ../pkg/licenses/LG-THINQ-NOTICE.txt and Apache-2.0.txt.
//! Country routing from LG ThinQ Connect; see README for pinned source.
pub fn host(country: &str) -> Option<&'static str> {
    if [
        "AU", "BD", "CN", "HK", "ID", "IN", "JP", "KH", "KR", "LA", "LK", "MM", "MY", "NP", "NZ", "PH", "SG", "TH",
        "TW", "VN",
    ]
    .contains(&country)
    {
        return Some("api-kic.lgthinq.com");
    }
    if [
        "AG", "AR", "AW", "BB", "BO", "BR", "BS", "BZ", "CA", "CL", "CO", "CR", "CU", "DM", "DO", "EC", "GD", "GT",
        "GY", "HN", "HT", "JM", "KN", "LC", "MX", "NI", "PA", "PE", "PR", "PY", "SR", "SV", "TT", "US", "UY", "VC",
        "VE",
    ]
    .contains(&country)
    {
        return Some("api-aic.lgthinq.com");
    }
    if [
        "AE", "AF", "AL", "AM", "AO", "AT", "AZ", "BA", "BE", "BF", "BG", "BH", "BJ", "BY", "CD", "CF", "CG", "CH",
        "CI", "CM", "CV", "CY", "CZ", "DE", "DJ", "DK", "DZ", "EE", "EG", "ES", "ET", "FI", "FR", "GA", "GB", "GE",
        "GH", "GM", "GN", "GQ", "GR", "HR", "HU", "IE", "IL", "IQ", "IR", "IS", "IT", "JO", "KE", "KG", "KW", "KZ",
        "LB", "LR", "LT", "LU", "LV", "LY", "MA", "MD", "ME", "MK", "ML", "MR", "MT", "MU", "MW", "NE", "NG", "NL",
        "NO", "OM", "PK", "PL", "PS", "PT", "QA", "RO", "RS", "RU", "RW", "SA", "SD", "SE", "SI", "SK", "SL", "SN",
        "SO", "ST", "SY", "TD", "TG", "TN", "TR", "TZ", "UA", "UG", "UZ", "XK", "YE", "ZA", "ZM",
    ]
    .contains(&country)
    {
        return Some("api-eic.lgthinq.com");
    }
    None
}
