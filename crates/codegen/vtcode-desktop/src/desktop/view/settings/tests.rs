use super::*;

#[test]
fn settings_tab_icons_cover_every_tab_exactly_once() {
    assert_eq!(SettingsTab::VtCode.icon(), None);
    assert_eq!(SettingsTab::Appearance.icon(), Some(IconName::Palette));
    assert_eq!(SettingsTab::Accessibility.icon(), Some(IconName::PersonStanding));
    assert_eq!(SettingsTab::Shortcuts.icon(), Some(IconName::Keyboard));
    assert_eq!(SettingsTab::Connections.icon(), Some(IconName::Plug));
    assert_eq!(SettingsTab::LocalModels.icon(), Some(IconName::Cpu));
    assert_eq!(SettingsTab::Notifications.icon(), Some(IconName::Bell));
    assert_eq!(SettingsTab::Storage.icon(), Some(IconName::HardDrive));
    assert_eq!(SettingsTab::ComputerUse.icon(), Some(IconName::MousePointerClick));
    assert_eq!(SettingsTab::About.icon(), Some(IconName::Info));
    let icons = SettingsTab::ALL.map(SettingsTab::icon);
    for (index, icon) in icons.iter().enumerate() {
        assert!(icons.iter().skip(index + 1).all(|other| other != icon), "duplicate nav icon {icon:?}");
    }
}

#[test]
fn vtcode_leads_the_settings_rail_and_about_closes_it() {
    assert_eq!(SettingsPage::ALL.first(), Some(&SettingsPage::Tab(SettingsTab::VtCode)));
    assert_eq!(SettingsPage::ALL.last(), Some(&SettingsPage::Tab(SettingsTab::About)));
    // CLI configuration sits just before About.
    assert_eq!(SettingsPage::ALL.get(SettingsPage::ALL.len() - 2), Some(&SettingsPage::Configuration));
    assert_eq!(SettingsTab::PAGE_COUNT, SettingsPage::ALL.len());
}

/// The list draws one opening element per section, so pages of one section must
/// stand together and sections must follow their declared order.
#[test]
fn settings_sections_are_contiguous() {
    assert!(SettingsPage::ALL.is_sorted_by_key(|page| page.section()));
    // Heading, six app pages, heading, then Connections.
    assert_eq!(SettingsPage::Tab(SettingsTab::Connections).nav_child_index(6), 8);
}
