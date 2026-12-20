impl ThemesScreen {
    fn preview(&mut self) {
        let Some(form) = self.colour_form.as_ref() else {
            return;
        };
        if !form.live {
            return;
        }
        match self.edited_config_themes(form) {
            Ok(themes) => {
                self.effects
                    .push(Effect::ReplaceBlocks(themes_kdl(&themes)));
                if let Some(form) = self.colour_form.as_mut() {
                    form.previewed = true;
                    form.error = None;
                }
            },
            Err(_) => {},
        }
    }
}
