pub fn open(c: &crate::config::Config) {
    let _ = c;
    crate::store::spool_add(1);
    super::helper();
    std::mem::drop(1);
}
