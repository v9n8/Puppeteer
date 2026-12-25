use super::sdk_permission_mode;

#[test]
fn every_mode_reaches_the_sdk_as_picked() {
    for mode in ["default", "acceptEdits", "bypassPermissions", "plan", "auto", "dontAsk"] {
        assert_eq!(sdk_permission_mode(mode), mode);
    }
    assert_eq!(sdk_permission_mode("yolo"), "default");
}
