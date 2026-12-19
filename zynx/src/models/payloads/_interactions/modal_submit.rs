// SPDX-License-Identifier: MIT
// Adapted from discord-api-types (c) vladfrangu
// Rust port and modifications (c) 2025 andrewdotdev

use crate::models::payloads::base::{
    APIBaseInteraction, APIDMInteractionWrapper, APIGuildInteractionWrapper,
    APIInteractionDataResolved,
};
use crate::models::payloads::channel::ComponentType;
use crate::models::payloads::responses::InteractionType;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmitTextInputComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub custom_id: String,
    pub value: String,
}

macro_rules! modal_select_component {
    ($name:ident, $component_type:ident) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            pub r#type: ComponentType,
            pub id: i32,
            pub custom_id: String,
            pub values: Vec<String>,
        }
    };
}

modal_select_component!(APIModalSubmitStringSelectComponent, StringSelect);
modal_select_component!(APIModalSubmitUserSelectComponent, UserSelect);
modal_select_component!(APIModalSubmitRoleSelectComponent, RoleSelect);
modal_select_component!(APIModalSubmitMentionableSelectComponent, MentionableSelect);
modal_select_component!(APIModalSubmitChannelSelectComponent, ChannelSelect);
modal_select_component!(APIModalSubmitFileUploadComponent, FileUpload);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmitRadioGroupComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub custom_id: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmitCheckboxGroupComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub custom_id: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmitCheckboxComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub custom_id: String,
    pub value: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmitColorPickerComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub custom_id: String,
    pub value: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ModalSubmitComponent {
    APIModalSubmitChannelSelectComponent(APIModalSubmitChannelSelectComponent),
    APIModalSubmitCheckboxComponent(APIModalSubmitCheckboxComponent),
    APIModalSubmitCheckboxGroupComponent(APIModalSubmitCheckboxGroupComponent),
    APIModalSubmitColorPickerComponent(APIModalSubmitColorPickerComponent),
    APIModalSubmitFileUploadComponent(APIModalSubmitFileUploadComponent),
    APIModalSubmitMentionableSelectComponent(APIModalSubmitMentionableSelectComponent),
    APIModalSubmitRadioGroupComponent(APIModalSubmitRadioGroupComponent),
    APIModalSubmitRoleSelectComponent(APIModalSubmitRoleSelectComponent),
    APIModalSubmitStringSelectComponent(APIModalSubmitStringSelectComponent),
    APIModalSubmitTextInputComponent(APIModalSubmitTextInputComponent),
    APIModalSubmitUserSelectComponent(APIModalSubmitUserSelectComponent),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModalSubmitActionRowComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub components: Vec<APIModalSubmitTextInputComponent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModalSubmitTextDisplayComponent {
    pub r#type: ComponentType,
    pub id: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModalSubmitLabelComponent {
    pub r#type: ComponentType,
    pub id: i32,
    pub component: ModalSubmitComponent,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum APIModalSubmissionComponent {
    ModalSubmitActionRowComponent(ModalSubmitActionRowComponent),
    ModalSubmitLabelComponent(ModalSubmitLabelComponent),
    ModalSubmitTextDisplayComponent(ModalSubmitTextDisplayComponent),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct APIModalSubmission {
    pub resolved: Option<APIInteractionDataResolved>,
    pub custom_id: String,
    pub components: Vec<APIModalSubmissionComponent>,
}

pub type APIModalSubmitInteraction = APIBaseInteraction<InteractionType, APIModalSubmission>;
pub type APIModalSubmitDMInteraction = APIDMInteractionWrapper<APIModalSubmitInteraction>;
pub type APIModalSubmitGuildInteraction = APIGuildInteractionWrapper<APIModalSubmitInteraction>;

crate::utils::serde::numeric_union!(ModalSubmitComponent, "/type", {
    3 => APIModalSubmitStringSelectComponent,
    4 => APIModalSubmitTextInputComponent,
    5 => APIModalSubmitUserSelectComponent,
    6 => APIModalSubmitRoleSelectComponent,
    7 => APIModalSubmitMentionableSelectComponent,
    8 => APIModalSubmitChannelSelectComponent,
    19 => APIModalSubmitFileUploadComponent,
    21 => APIModalSubmitRadioGroupComponent,
    22 => APIModalSubmitCheckboxGroupComponent,
    23 => APIModalSubmitCheckboxComponent,
    28 => APIModalSubmitColorPickerComponent,
});

crate::utils::serde::numeric_union!(APIModalSubmissionComponent, "/type", {
    1 => ModalSubmitActionRowComponent,
    10 => ModalSubmitTextDisplayComponent,
    18 => ModalSubmitLabelComponent,
});
