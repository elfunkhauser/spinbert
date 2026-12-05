use crate::ble::BleError;
use jni::{
    EnvUnowned, JavaVM, errors::ThrowRuntimeExAndDefault, jni_mangle, jni_sig, jni_str,
    objects::JObject, refs::Global, sys::jboolean,
};
use std::sync::OnceLock;

static BLUETOOTH_PERMISSION: OnceLock<(Global<JObject<'static>>, BleError)> = OnceLock::new();
static BLUETOOTH_STATE: OnceLock<Global<JObject<'static>>> = OnceLock::new();
static LOCATION_ENABLED: OnceLock<Global<JObject<'static>>> = OnceLock::new();

#[jni_mangle("io.github.elfunkhauser.yeetletics.MainActivity")]
pub fn initialize_native<'local>(
    mut env: EnvUnowned<'local>,
    _: JObject<'local>,
    context: JObject<'local>,
    bluetooth_allowed: JObject<'local>,
    needs_location: jboolean,
    bluetooth_state: JObject<'local>,
    location_enabled: JObject<'local>,
) {
    env.with_env(|env| -> btleplug::Result<()> {
        rustls_platform_verifier::android::init_with_env(env, context)?;
        btleplug::platform::init(env)?;
        let denial = if needs_location {
            BleError::LocationPermissionDenied
        } else {
            BleError::PermissionDenied
        };
        let _ = BLUETOOTH_PERMISSION.set((env.new_global_ref(bluetooth_allowed)?, denial));
        let _ = BLUETOOTH_STATE.set(env.new_global_ref(bluetooth_state)?);
        let _ = LOCATION_ENABLED.set(env.new_global_ref(location_enabled)?);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

pub(crate) fn check_bluetooth_permissions() -> Result<(), BleError> {
    let (check, denial) = BLUETOOTH_PERMISSION.get().ok_or(BleError::Unavailable)?;
    if !boolean_supplier_value(check)? {
        return Err(*denial);
    }
    Ok(())
}

pub(crate) fn check_location_services() -> Result<(), BleError> {
    let check = LOCATION_ENABLED.get().ok_or(BleError::Unavailable)?;
    if !boolean_supplier_value(check)? {
        return Err(BleError::LocationPermissionDenied);
    }
    Ok(())
}

fn boolean_supplier_value(check: &Global<JObject<'static>>) -> Result<bool, BleError> {
    JavaVM::singleton()
        .and_then(|vm| {
            vm.attach_current_thread(|env| {
                env.call_method(check, jni_str!("getAsBoolean"), jni_sig!("()Z"), &[])?
                    .z()
            })
        })
        .map_err(|_| BleError::Transport)
}

pub(crate) fn check_bluetooth_adapter() -> Result<(), BleError> {
    check_bluetooth_permissions()?;
    let check = BLUETOOTH_STATE.get().ok_or(BleError::Unavailable)?;
    let state = JavaVM::singleton()
        .and_then(|vm| {
            vm.attach_current_thread(|env| {
                env.call_method(check, jni_str!("getAsInt"), jni_sig!("()I"), &[])?
                    .i()
            })
        })
        .map_err(|_| BleError::Transport)?;
    match state {
        -1 => Err(BleError::Unavailable),
        0 => Err(BleError::AdapterOff),
        1 => Ok(()),
        _ => Err(BleError::Transport),
    }
}
