use super::*;

#[component]
pub(super) fn choice<T: Copy + Eq>(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut T,
    options: &[(T, &str)],
    width: f32,
) -> bool {
    let entries = options
        .iter()
        .enumerate()
        .map(|(i, (v, name))| SelectOption::new(i, *v, name))
        .collect::<Vec<_>>();
    select(label, value, &entries).width(width).show(ui)
}
