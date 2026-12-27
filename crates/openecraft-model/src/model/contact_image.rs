//! How a contact image is drawn (roadmap F07.6): its form and its options, set for the project
//! ([`CrossRefs`]) and for one device in its place ([`super::SymbolInst::contact_image_style`]).

use super::*;

/// The options of a contact image; all off draws it as it always was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ContactImageOptions {
    /// The cross references stand left of the contacts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub references_left: bool,
    /// The contacts stand upright side by side instead of in rows; a table is turned.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upright: bool,
    /// The cross references of normally closed and changeover contacts are underlined.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub underline_nc: bool,
    /// Texts at [`ContactImageOptions::SMALL`] of their height.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub small_texts: bool,
    /// The first connection point designation of each contact is left out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_first_pin: bool,
    /// The second connection point designation of each contact is left out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_second_pin: bool,
    /// The contacts of the parts that are not placed are left out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub placed_only: bool,
    /// Headings of the columns of a table; an empty one shows the contact itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_heading: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub no_heading: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nc_heading: String,
}

/// An option that is on or off: its name in the commands and its field.
pub type ContactImageFlag = (&'static str, fn(&mut ContactImageOptions) -> &mut bool);
/// A heading of the table: its name in the commands and its field.
pub type ContactImageHeading = (&'static str, fn(&mut ContactImageOptions) -> &mut String);

impl ContactImageOptions {
    /// Height of small texts in proportion to the usual ones.
    pub const SMALL: f32 = 0.75;

    pub const FLAGS: [ContactImageFlag; 7] = [
        ("references_left", |o| &mut o.references_left),
        ("upright", |o| &mut o.upright),
        ("underline_nc", |o| &mut o.underline_nc),
        ("small_texts", |o| &mut o.small_texts),
        ("hide_first_pin", |o| &mut o.hide_first_pin),
        ("hide_second_pin", |o| &mut o.hide_second_pin),
        ("placed_only", |o| &mut o.placed_only),
    ];

    pub const HEADINGS: [ContactImageHeading; 3] =
        [("main_heading", |o| &mut o.main_heading), ("no_heading", |o| &mut o.no_heading), ("nc_heading", |o| &mut o.nc_heading)];

    /// Factor of the height of the texts.
    pub fn text_factor(&self) -> f32 {
        if self.small_texts { Self::SMALL } else { 1.0 }
    }
}

/// Form and options of the contact image of one device, in place of those of the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ContactImageStyle {
    #[serde(skip_serializing_if = "is_zero")]
    pub form: ContactImageForm,
    #[serde(skip_serializing_if = "is_zero")]
    pub options: ContactImageOptions,
}

impl CrossRefs {
    /// Form and options of the project.
    pub fn contact_image_style(&self) -> ContactImageStyle {
        ContactImageStyle { form: self.contact_image_form, options: self.contact_image_options.clone() }
    }
}

impl SymbolInst {
    /// Form and options of the contact image of this symbol: its own, else those of the project.
    pub fn contact_image_style(&self, prj: &Project) -> ContactImageStyle {
        self.contact_image_style.clone().unwrap_or_else(|| prj.xref.contact_image_style())
    }

    /// Form of the contact image of this symbol.
    pub fn contact_image_form(&self, prj: &Project) -> ContactImageForm {
        self.contact_image_style.as_ref().map_or(prj.xref.contact_image_form, |s| s.form)
    }
}
