use super::*;

impl Names {
    /// Whether union `id` is a synthesized declaration behind anonymous unions (A24).
    pub(in crate::check) fn is_anonymous_union(&self, id: usize) -> bool {
        // The synthesized declarations take the last ids, one after another.
        matches!(self.anonymous_unions.as_slice(), [first, .., last] if (*first..=*last).contains(&id))
    }

    /// Moves the `E1040`s of `renamed` into `diagnostics`.
    pub(in crate::check) fn flush_renamed<'d>(
        &self,
        diagnostics: &'d mut Diagnostics,
    ) -> &'d mut Diagnostics {
        for error in self.renamed.lock().expect("renamed names").drain(..) {
            diagnostics.push(error);
        }
        diagnostics
    }

    /// E30: with several packages, records what the code of each may name: its own modules,
    /// those of the packages that its manifest lists in `[dependencies]`, each under the
    /// namespace that the entry gives it, and std's. Two modules that one package would write
    /// with one full name are reported as a duplicate module.
    pub(in crate::check) fn scope_packages(
        &mut self,
        modules: &[ModuleInput<'_>],
        diagnostics: &mut Diagnostics,
    ) {
        let scopes: BTreeMap<usize, &crate::package::PackageScope> = modules
            .iter()
            .filter_map(|module| module.scope)
            .map(|scope| (scope.index, scope))
            .collect();
        let Some((&last, _)) = scopes.iter().next_back().filter(|_| scopes.len() > 1) else {
            return;
        };
        let mut owned = vec![Vec::new(); last + 1];
        for (source, module) in modules.iter().enumerate() {
            if let Some(scope) = module.scope {
                owned[scope.index].push((source, module));
            }
        }
        let std: Vec<(&String, &String)> = self
            .full_modules
            .iter()
            .filter(|(_, key)| self.modules[*key] == ModuleOrigin::Std)
            .collect();
        let mut packages: Vec<PackageNames> = Vec::new();
        packages.resize_with(last + 1, PackageNames::default);
        for (&index, scope) in &scopes {
            let package = &mut packages[index];
            package.visible = std::iter::once(index)
                .chain(scope.dependencies.iter().map(|(dependency, _)| *dependency))
                .collect();
            package.visible.sort_unstable();
            package.visible.dedup();
            package.modules = std
                .iter()
                .map(|(full, key)| ((*full).clone(), (*key).clone()))
                .collect();
            let own = (index, None);
            let named = scope
                .dependencies
                .iter()
                .map(|(dependency, namespace)| (*dependency, namespace.as_deref()));
            for (owner, renamed) in std::iter::once(own).chain(named) {
                // A package without a module has no entry.
                for (source, module) in owned.get(owner).into_iter().flatten() {
                    let full =
                        scopes[&owner].written(module.namespace, module_stem(module.name), renamed);
                    let taken = package
                        .modules
                        .get(&full)
                        .is_some_and(|key| key != module.name);
                    if taken {
                        let span = module
                            .program
                            .namespace
                            .as_ref()
                            .map_or(Span::default(), |declared| declared.path.span);
                        diagnostics.push(Diagnostic::of(
                            DiagnosticKind::DuplicateModule,
                            format!(
                                "module '{}' is declared by more than one file; rename a file or change its namespace",
                                namespace_display(&full)
                            ),
                            span.in_source(*source),
                        ));
                    } else {
                        package.modules.insert(full, module.name.to_owned());
                    }
                }
            }
        }
        self.packages = packages;
    }

    /// The `PackageScope::index` of the package of `module` when the program has several
    /// packages (E30), which then limit what `module` names.
    fn package(&self, module: &str) -> Option<usize> {
        if self.packages.is_empty() {
            return None;
        }
        self.module_packages.get(module).copied()
    }

    /// The `PackageScope::index` of the package that declares `module` (E30): `None` for a
    /// module that no manifest governs and for std.
    pub(in crate::check) fn owner(&self, module: &str) -> Option<usize> {
        self.module_packages.get(module).copied()
    }

    /// `owner` when `module` is of a dependency package: the root package, which no package
    /// depends on, has `None`.
    pub(in crate::check) fn dependency(&self, module: &str) -> Option<usize> {
        self.owner(module)
            .filter(|_| !self.root_user_modules.contains(module))
    }

    /// The `PackageScope::index` of the package that `validate_orphan_instance` treats as owning
    /// `module` (E30, E35): dependency packages always, and the root package when
    /// `orphan_as_dependency` is enabled (`build --emit tzlib`, `publish`, `.tzlib` `check`/`audit`).
    pub(in crate::check) fn orphan_package(&self, module: &str) -> Option<usize> {
        self.dependency(module).or_else(|| {
            self.orphan_as_dependency
                .contains(module)
                .then(|| self.owner(module))
                .flatten()
        })
    }

    /// Module keys by the full name that code in `requester` writes: with several packages
    /// those in sight of its package (E30), and every module otherwise.
    pub(in crate::check) fn modules_in_sight(&self, requester: &str) -> &BTreeMap<String, String> {
        match self.package(requester) {
            Some(package) => &self.packages[package].modules,
            None => &self.full_modules,
        }
    }

    /// Whether the code of `package` finds the declarations of `module` by a name without a
    /// module (E30): those of its own modules and of the packages that its manifest names.
    fn in_sight(&self, package: usize, module: &str) -> bool {
        self.module_packages
            .get(module)
            .is_none_or(|owner| self.packages[package].visible.contains(owner))
    }

    /// Whether code in `requester` may see declarations of `target` under package scope (E30).
    /// Returns `true` for single-package or manifest-less programs.
    pub(in crate::check) fn in_sight_module(&self, requester: &str, target: &str) -> bool {
        self.package(requester)
            .is_none_or(|package| self.in_sight(package, target))
    }

    /// E37 Item 1: `duplicate_of` using the span recorded in `decl_spans`, adding a note when both
    /// declarations carry `@cfg(...)` conditions that hold for the current target.
    pub(in crate::check) fn duplicate_decl(&self, qualified: &str, name: &Ident) -> Diagnostic {
        let first = self.decl_spans.get(qualified).copied();
        self.duplicate_with(name, first)
    }

    pub(in crate::check) fn duplicate_with(&self, name: &Ident, first: Option<Span>) -> Diagnostic {
        let mut error = duplicate_of(name, first);
        if let Some(first_span) = first
            && let Some(target) = self.cfg_target
            && let Some(first_cfg) = self.cfg_active.get(&(first_span.source, first_span.start))
            && let Some(second_cfg) = self.cfg_active.get(&(name.span.source, name.span.start))
        {
            error = error.related(
                RelatedRole::Note,
                format!(
                    "both {first_cfg} and {second_cfg} hold for {}",
                    target.cache_key()
                ),
                name.span,
            );
        }
        error
    }

    /// E37 Item 2: returns help text and declaration span when a missing name matches a
    /// declaration excluded by `@cfg(...)` in the same package (or an in-sight module).
    pub(in crate::check) fn excluded_cfg_help(
        &self,
        requester: &str,
        name: &str,
        is_type: bool,
    ) -> Option<(String, Span)> {
        let target = self.cfg_target?;
        let requester_owner = self.owner(requester);
        let qualified_target = name
            .rsplit_once('.')
            .map(|(m, member)| (self.module_path(requester, m), m, member));
        let matches = |entry: &crate::syntax::ExcludedCfg, module_key: &str| {
            if entry.is_type != is_type || (module_key != requester && !entry.public) {
                return false;
            }
            match qualified_target {
                Some((Some(target_key), _, member)) => {
                    entry.name == member && module_key == target_key
                }
                Some((None, m, member)) => {
                    entry.name == member
                        && crate::package::without_instance(&self.module_display(module_key)) == m
                }
                None => entry.name == name,
            }
        };
        let found = self
            .cfg_excluded
            .iter()
            .find(|(module_key, entry)| module_key == requester && matches(entry, module_key))
            .or_else(|| {
                self.cfg_excluded.iter().find(|(module_key, entry)| {
                    self.owner(module_key) == requester_owner && matches(entry, module_key)
                })
            })
            .or_else(|| {
                self.cfg_excluded.iter().find(|(module_key, entry)| {
                    self.in_sight_module(requester, module_key) && matches(entry, module_key)
                })
            })?;
        Some((
            format!(
                "'{name}' is declared under {}, which does not hold for {}",
                found.1.condition,
                target.cache_key()
            ),
            found.1.span,
        ))
    }

    /// E36: formats the help message when `target_module` is declared in a package outside
    /// `requester`'s `[dependencies]`. Returns `None` for single-package programs or in-sight
    /// modules so existing diagnostics stay byte-identical.
    fn out_of_scope_help(
        &self,
        requester: &str,
        display: &str,
        target_module: &str,
    ) -> Option<String> {
        if self.packages.is_empty() || self.in_sight_module(requester, target_module) {
            return None;
        }
        let owner = self.owner(target_module)?;
        let display = crate::package::without_instance(display);
        match self.package_names.get(&owner) {
            Some(name) => Some(format!(
                "'{display}' is in package '{name}', which this package does not name in [dependencies]; add it to Tsuzuri.toml to use it"
            )),
            None => Some(format!(
                "'{display}' is in the root package, which a dependency package cannot depend on"
            )),
        }
    }

    /// E36: returns `[dependencies]` help when a missing value/module path `name` in `requester`
    /// resolves in an out-of-scope package.
    pub(in crate::check) fn out_of_scope_value_help(
        &self,
        requester: &str,
        name: &str,
    ) -> Option<String> {
        if self.packages.is_empty() {
            return None;
        }
        if let Some((module_part, member)) = name.rsplit_once('.') {
            for (key, &origin) in &self.modules {
                if origin != ModuleOrigin::User || self.in_sight_module(requester, key) {
                    continue;
                }
                let module_display = self.module_display(key);
                let shown = crate::package::without_instance(&module_display);
                if shown != module_part {
                    continue;
                }
                let qualified = format!("{key}.{member}");
                let public_fn = self
                    .functions
                    .get(&qualified)
                    .is_some_and(|info| info.visibility == Visibility::Public);
                let public_case = self
                    .cases
                    .get(&qualified)
                    .is_some_and(|case| case.info.visibility == Visibility::Public);
                if public_fn || public_case {
                    let display = format!("{shown}.{member}");
                    return self.out_of_scope_help(requester, &display, key);
                }
            }
            return None;
        }
        if !name.contains('.') {
            for (key, &origin) in &self.modules {
                if origin != ModuleOrigin::User || self.in_sight_module(requester, key) {
                    continue;
                }
                let module_display = self.module_display(key);
                let shown = crate::package::without_instance(&module_display);
                if shown == name {
                    return self.out_of_scope_help(requester, shown, key);
                }
            }
        }
        if !name.contains(['.', ':']) {
            let mut found: Option<(&str, &str)> = None;
            let mut package_name: Option<Option<&str>> = None;
            for qualified in self.case_aliases.get(name).into_iter().flatten() {
                let case = &self.cases[qualified];
                if case.info.visibility != Visibility::Public
                    || self.in_sight_module(requester, &case.info.module)
                {
                    continue;
                }
                let owner = self.owner(&case.info.module)?;
                let pkg = self.package_names.get(&owner).map(String::as_str);
                match package_name {
                    None => {
                        package_name = Some(pkg);
                        found = Some((qualified.as_str(), case.info.module.as_str()));
                    }
                    Some(prev) if prev == pkg => {}
                    Some(_) => return None,
                }
            }
            if let Some((qualified, module)) = found {
                let shown = format!(
                    "{}.{}",
                    crate::package::without_instance(&self.module_display(module)),
                    qualified.rsplit('.').next().unwrap_or(qualified)
                );
                return self.out_of_scope_help(requester, &shown, module);
            }
        }
        None
    }

    /// E36: returns `[dependencies]` help when a missing type name `name` in `requester` resolves
    /// to a public declaration in an out-of-scope package.
    pub(in crate::check) fn out_of_scope_type_help(
        &self,
        requester: &str,
        name: &str,
    ) -> Option<String> {
        if self.packages.is_empty() {
            return None;
        }
        let public_info = |qualified: &str| -> Option<&NameInfo> {
            self.records
                .get(qualified)
                .or_else(|| self.unions.get(qualified))
                .or_else(|| self.handles.get(qualified))
                .or_else(|| self.type_aliases.get(qualified).map(|(info, _)| info))
                .filter(|info| info.visibility == Visibility::Public)
        };
        if let Some((module_part, member)) = name.rsplit_once('.') {
            for (key, &origin) in &self.modules {
                if origin != ModuleOrigin::User || self.in_sight_module(requester, key) {
                    continue;
                }
                let module_display = self.module_display(key);
                let shown = crate::package::without_instance(&module_display);
                if shown != module_part {
                    continue;
                }
                let qualified = format!("{key}.{member}");
                if let Some(info) = public_info(&qualified) {
                    let display = if module_stem(key) == member {
                        shown.to_owned()
                    } else {
                        format!("{shown}.{member}")
                    };
                    return self.out_of_scope_help(requester, &display, &info.module);
                }
            }
            return None;
        }
        if !name.contains('.') {
            for (key, &origin) in &self.modules {
                if origin != ModuleOrigin::User || self.in_sight_module(requester, key) {
                    continue;
                }
                let module_display = self.module_display(key);
                let shown = crate::package::without_instance(&module_display);
                if shown == name
                    && let Some(info) = public_info(&format!("{key}.{}", module_stem(key)))
                {
                    return self.out_of_scope_help(requester, shown, &info.module);
                }
            }
        }
        if !name.contains(['.', ':']) {
            let mut found: Option<(&str, &str)> = None;
            let mut package_name: Option<Option<&str>> = None;
            for qualified in self
                .record_aliases
                .get(name)
                .into_iter()
                .flatten()
                .chain(self.union_aliases.get(name).into_iter().flatten())
                .chain(self.handle_aliases.get(name).into_iter().flatten())
                .chain(self.type_alias_names.get(name).into_iter().flatten())
            {
                let Some(info) = public_info(qualified) else {
                    continue;
                };
                if self.in_sight_module(requester, &info.module) {
                    continue;
                }
                let owner = self.owner(&info.module)?;
                let pkg = self.package_names.get(&owner).map(String::as_str);
                match package_name {
                    None => {
                        package_name = Some(pkg);
                        found = Some((qualified.as_str(), info.module.as_str()));
                    }
                    Some(prev) if prev == pkg => {}
                    Some(_) => return None,
                }
            }
            if let Some((qualified, module)) = found {
                let member = qualified.rsplit('.').next().unwrap_or(qualified);
                let module_display = self.module_display(module);
                let shown = crate::package::without_instance(&module_display);
                let display = if module_stem(module) == member {
                    shown.to_owned()
                } else {
                    format!("{shown}.{member}")
                };
                return self.out_of_scope_help(requester, &display, module);
            }
        }
        None
    }

    pub(in crate::check) fn local_function(&self, module: &str, name: &str) -> Option<usize> {
        let module = self.symbols.lookup(module)?;
        let name = self.symbols.lookup(name)?;
        self.function_ids.get(&(module, name)).copied()
    }

    pub(in crate::check) fn origin(&self, module: &str) -> ModuleOrigin {
        self.modules
            .get(module)
            .copied()
            .unwrap_or(ModuleOrigin::User)
    }

    pub(in crate::check) fn handle_origin(&self, qualified: &str) -> ModuleOrigin {
        self.handles
            .get(qualified)
            .map_or(ModuleOrigin::Std, |info| self.origin(&info.module))
    }

    /// The module origins whose declarations `requester` searches, in order;
    /// std code never sees user declarations (GUIDE D-07).
    pub(in crate::check) fn tiers(&self, requester: &str) -> &'static [ModuleOrigin] {
        match self.origin(requester) {
            ModuleOrigin::User => &[ModuleOrigin::User, ModuleOrigin::Std],
            ModuleOrigin::Std => &[ModuleOrigin::Std],
        }
    }

    /// Whether code in `requester` may name the declarations of `module`.
    pub(in crate::check) fn searchable(&self, requester: &str, module: &str) -> bool {
        self.modules
            .get(module)
            .is_some_and(|origin| self.tiers(requester).contains(origin))
    }

    /// Whether `requester` may name the module of a qualified `Module.name`.
    pub(in crate::check) fn searchable_path(&self, requester: &str, qualified: &str) -> bool {
        qualified
            .rsplit_once('.')
            .is_some_and(|(module, _)| self.searchable(requester, module))
    }

    /// E18: the std module of a removed or renamed name (`removed_feature`) that `spelled`, the
    /// module written before the name (`Channel`, `std::Channel`), names from `requester`, and
    /// the namespace written before it (`std::` or nothing). `Channel` and `Net` must resolve to
    /// the std module, and `Task` and `Async`, whose modules are gone, to no module: a module of
    /// the program with the name is the program's own, and a name that it lacks is the `E1002`
    /// or `E1004` of any module.
    pub(in crate::check) fn removed_module<'s>(
        &self,
        requester: &str,
        spelled: &'s str,
    ) -> Option<(&'static str, &'s str)> {
        let (prefix, last) = match spelled.rsplit_once("::") {
            Some((namespace, last)) if namespace == crate::stdlib::NAMESPACE => {
                (&spelled[..namespace.len() + 2], last)
            }
            Some(_) => return None,
            None => ("", spelled),
        };
        let module = match last {
            "Channel" => "Channel",
            "Net" => "Net",
            "Task" => "Task",
            "Async" => "Async",
            _ => return None,
        };
        self.names_std_module(requester, spelled, module)
            .then_some((module, prefix))
    }

    /// Whether `spelled` (`DataChannel`, `std::DataChannel`) names the std module `target` from
    /// `requester`, unambiguously: the loaded std module of that key, or no module at all for a
    /// name that std has no module of (the removed `Task` and `Async`, the builtin `Routine`). A
    /// module of the program, a `using` that makes the name ambiguous, and a namespace `std` of
    /// the program that holds the name all fail it (E18).
    pub(in crate::check) fn names_std_module(
        &self,
        requester: &str,
        spelled: &str,
        target: &str,
    ) -> bool {
        if self
            .check_module(requester, spelled, Span::default())
            .is_err()
        {
            return false;
        }
        let resolved = self.module_path(requester, spelled);
        if self.modules.get(target) == Some(&ModuleOrigin::Std) {
            resolved == Some(target)
        } else {
            resolved.is_none()
        }
    }

    /// `removed_module` for the qualified type or value name `qualified` (`Channel.Sender`,
    /// `std::Async.Operation`) when `removed_feature` knows its member: the std module, the
    /// namespace written before it, and the member.
    pub(in crate::check) fn removed_qualified<'s>(
        &self,
        requester: &str,
        qualified: &'s str,
    ) -> Option<(&'static str, &'s str, &'s str)> {
        let (written, member) = qualified.rsplit_once('.')?;
        if written.contains('.') {
            return None;
        }
        let (module, prefix) = self.removed_module(requester, written)?;
        removed_feature(module, member).map(|_| (module, prefix, member))
    }

    /// The `E1040` at `span` of the removed name `spelled.member` written in `requester`, which
    /// covers the whole qualified name, and the name that replaced it as the fix writes it. The
    /// message and the replacement name the modules as written: `std::Channel.bounded` is now
    /// `std::DataChannel.bounded` (E18). Where the bare replacement module would name a module of
    /// the program (its own `DataChannel` or `Routine`), the replacement says `std::`, so that
    /// the fix keeps the meaning.
    pub(in crate::check) fn removed_written(
        &self,
        requester: &str,
        spelled: &str,
        member: &str,
        span: Span,
        takes_bare: &dyn Fn(&str) -> bool,
    ) -> Option<(Diagnostic, Option<String>)> {
        let (module, prefix) = self.removed_module(requester, spelled)?;
        let (kind, message, help, replacement) = removed_feature(module, member)?;
        let mut message = if prefix.is_empty() {
            message
        } else {
            message.replacen(&format!("'{module}."), &format!("'{prefix}{module}."), 1)
        };
        // The replacement as written: after `std::`, with `std::`; else bare, or with `std::`
        // where the bare module is not the std one or `takes_bare` holds for its name (in a value
        // position, a local binding or a union of the module with the name:
        // `Checker::takes_bare_module`). Where neither spelling names it, there is no fix and no
        // recovery.
        let replacement = replacement.and_then(|text| {
            let (target, _) = text.rsplit_once('.')?;
            let candidates: &[&str] = if prefix.is_empty() {
                &["", "std::"]
            } else {
                &[prefix]
            };
            let chosen = candidates.iter().find(|candidate| {
                !(candidate.is_empty() && takes_bare(target))
                    && self.names_std_module(requester, &format!("{candidate}{target}"), target)
            })?;
            let written = format!("{chosen}{text}");
            message = message.replace(&format!("'{text}'"), &format!("'{written}'"));
            Some(written)
        });
        let diagnostic = Diagnostic::of(kind, message, span).with_help(help);
        let diagnostic = match &replacement {
            Some(text) => diagnostic.fix(
                format!("write '{text}'"),
                crate::diagnostic::Applicability::Certain,
                vec![crate::diagnostic::Edit {
                    span,
                    text: text.clone(),
                }],
            ),
            None => diagnostic,
        };
        Some((diagnostic, replacement))
    }

    /// The `E1040` of a type of the removed `Async` (TZ13) named `name` at `span`, written in
    /// `requester`: the bare `Async` (`Async.Async`) or a qualified name of the module.
    pub(in crate::check) fn removed_async_type(
        &self,
        requester: &str,
        name: &str,
        span: Span,
    ) -> Option<Diagnostic> {
        if name == "Async" {
            return Some(
                Diagnostic::of(
                    DiagnosticKind::RemovedAsync,
                    "the type 'Async' was removed",
                    span,
                )
                .with_help(ASYNC_TYPE_HELP),
            );
        }
        let (module, _, member) = self.removed_qualified(requester, name)?;
        let (written, _) = name.rsplit_once('.')?;
        (module == "Async")
            .then(|| self.removed_written(requester, written, member, span, &|_| false))?
            .map(|(diagnostic, _)| diagnostic)
    }

    /// The key of the module that `path` (`Name` or `A::B::Name`) names from
    /// `requester`. The requester's namespace, then for a bare name the
    /// namespaces of its `using` declarations, and then each enclosing
    /// namespace qualify `path`, innermost first; a bare name may also be a
    /// module key. A bare name that several `using` namespaces hold names
    /// nothing (see `check_module`).
    pub(in crate::check) fn module_path(&self, requester: &str, path: &str) -> Option<&str> {
        self.module_path_with(requester, path, None)
    }

    /// `module_path` as if the std module `unloaded` were loaded too: the key of an opt-in std
    /// module that the check does not load, which is its name, in the namespace `std` (PB08 O6).
    /// The language server loads only the opt-in modules that the sources name, and `type_pool`
    /// asks what a check that loads every std module would find: a user module of that name in
    /// the requester's namespace, an enclosing one or a `using` namespace still answers first,
    /// and `using std` beside a `using` namespace that holds a module of that name makes the bare
    /// name name nothing.
    pub(in crate::check) fn module_path_with<'s>(
        &'s self,
        requester: &str,
        path: &str,
        unloaded: Option<&'s str>,
    ) -> Option<&'s str> {
        if path.contains('.') || path.starts_with(KEY_PATH) {
            return None;
        }
        debug_assert!(unloaded.is_none_or(|key| !self.modules.contains_key(key)));
        let bare = !path.contains("::");
        let dotted = if bare {
            std::borrow::Cow::Borrowed(path)
        } else {
            std::borrow::Cow::Owned(path.replace("::", "."))
        };
        // The key of the module whose full name is `full`, the unloaded module's included.
        let in_sight = self.modules_in_sight(requester);
        let module = |full: &str| -> Option<&'s str> {
            in_sight.get(full).map(String::as_str).or_else(|| {
                unloaded.filter(|key| {
                    full.strip_prefix(crate::stdlib::NAMESPACE)
                        .and_then(|rest| rest.strip_prefix('.'))
                        == Some(*key)
                })
            })
        };
        let mut scope = self
            .module_namespaces
            .get(requester)
            .map_or("", String::as_str);
        let mut usings = self.module_usings.get(requester).filter(|_| bare);
        loop {
            let found = if scope.is_empty() {
                module(dotted.as_ref())
            } else {
                module(&format!("{scope}.{dotted}"))
            };
            if let Some(key) = found {
                return Some(key);
            }
            if let Some(namespaces) = usings.take() {
                let mut imported =
                    self.imported(requester, namespaces, path)
                        .chain(unloaded.filter(|key| {
                            *key == path
                                && namespaces
                                    .iter()
                                    .any(|namespace| namespace == crate::stdlib::NAMESPACE)
                        }));
                match (imported.next(), imported.next()) {
                    (Some(key), None) => return Some(key),
                    (Some(_), Some(_)) => return None,
                    _ => {}
                }
            }
            if scope.is_empty() {
                break;
            }
            scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
        // E30: a key without a namespace is a module of the root package or of std, and the
        // packages that the root package depends on do not name the root's modules.
        let package = self.package(requester);
        bare.then(|| {
            self.modules
                .get_key_value(path)
                .map(|(key, _)| key.as_str())
                .filter(|key| package.is_none_or(|package| self.in_sight(package, key)))
                .or_else(|| unloaded.filter(|key| *key == path))
        })
        .flatten()
    }

    /// The keys of the modules named `name` in `namespaces`, as code in `requester` writes them.
    pub(in crate::check) fn imported<'s>(
        &'s self,
        requester: &str,
        namespaces: &'s [String],
        name: &str,
    ) -> impl Iterator<Item = &'s str> {
        let in_sight = self.modules_in_sight(requester);
        namespaces.iter().filter_map(move |namespace| {
            in_sight
                .get(&format!("{namespace}.{name}"))
                .map(String::as_str)
        })
    }

    /// Rejects a module name that the `using` declarations of `requester`
    /// make ambiguous: several of their namespaces hold a module named
    /// `name`, and the requester's own namespace holds none.
    pub(in crate::check) fn check_module(
        &self,
        requester: &str,
        name: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some(namespaces) = self
            .module_usings
            .get(requester)
            .filter(|_| !name.contains(['.', ':']))
        else {
            return Ok(());
        };
        let scope = self
            .module_namespaces
            .get(requester)
            .map_or("", String::as_str);
        let own = if scope.is_empty() {
            name.to_owned()
        } else {
            format!("{scope}.{name}")
        };
        let in_sight = self.modules_in_sight(requester);
        if in_sight.contains_key(&own)
            || self.imported(requester, namespaces, name).nth(1).is_none()
        {
            return Ok(());
        }
        let modules = namespaces
            .iter()
            .map(|namespace| format!("{namespace}.{name}"))
            .filter(|full| in_sight.contains_key(full))
            .map(|full| format!("'{}'", namespace_display(&full)))
            .collect::<Vec<_>>()
            .join(", ");
        Err(Diagnostic::of(
            DiagnosticKind::AmbiguousName,
            format!(
                "'{name}' is ambiguous: using declarations make the modules {modules} visible; qualify it with its namespace"
            ),
            span,
        ))
    }

    /// Rejects `path` when the `using` declarations make the module name that
    /// starts it ambiguous. A namespace path such as `A::B.f` and a key path
    /// do not search `using` namespaces.
    pub(in crate::check) fn check_path(
        &self,
        requester: &str,
        path: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if path.contains("::") {
            return Ok(());
        }
        let Some((first, _)) = path.split_once('.') else {
            return Ok(());
        };
        self.check_module(requester, first, span)
    }

    /// The namespace that `path` (`A::B`) names from `requester`, as `using
    /// path` imports it: `path` in the requester's namespace or an enclosing
    /// one, innermost first, when it holds a module that `requester` may search.
    pub(in crate::check) fn namespace_path(&self, requester: &str, path: &str) -> Option<String> {
        if path.contains('.') || path.starts_with(KEY_PATH) {
            return None;
        }
        let path = path.replace("::", ".");
        let mut scope = self
            .module_namespaces
            .get(requester)
            .map_or("", String::as_str);
        loop {
            let namespace = if scope.is_empty() {
                path.clone()
            } else {
                format!("{scope}.{path}")
            };
            let prefix = format!("{namespace}.");
            if self
                .modules_in_sight(requester)
                .range(prefix.clone()..)
                .take_while(|(full, _)| full.starts_with(&prefix))
                .any(|(_, key)| self.searchable(requester, key))
            {
                return Some(namespace);
            }
            if scope.is_empty() {
                return None;
            }
            scope = scope.rsplit_once('.').map_or("", |(parent, _)| parent);
        }
    }

    /// `path` split where its module ends: the module's key and the member path in it.
    pub(in crate::check) fn member_path<'s, 'p>(
        &'s self,
        requester: &str,
        path: &'p str,
    ) -> Option<(&'s str, &'p str)> {
        let start = path.rfind("::").map_or(0, |at| at + 2);
        let dot = path[start..].find('.').map(|at| start + at)?;
        let key = self.module_path(requester, &path[..dot])?;
        Some((key, &path[dot + 1..]))
    }

    /// The table key of the declaration that `path` names, when its member path is one name:
    /// `A.B.f` (module `A`) has none, `A::B.f` has `A.B.f`. A key path keeps its suffix after
    /// `KEY_PATH`, and a bare name or module path without members stays as written. `None` means
    /// that the module part names no module or the member path names more than one segment.
    pub(in crate::check) fn declaration_key<'p>(
        &self,
        requester: &str,
        path: &'p str,
    ) -> Option<std::borrow::Cow<'p, str>> {
        if let Some(qualified) = path.strip_prefix(KEY_PATH) {
            return Some(std::borrow::Cow::Borrowed(qualified));
        }
        let start = path.rfind("::").map_or(0, |at| at + 2);
        let Some(dot) = path[start..].find('.').map(|at| start + at) else {
            return Some(std::borrow::Cow::Borrowed(path));
        };
        let member = &path[dot + 1..];
        if member.contains('.') {
            return None;
        }
        let key = self.module_path(requester, &path[..dot])?;
        Some(if key == &path[..dot] {
            std::borrow::Cow::Borrowed(path)
        } else {
            std::borrow::Cow::Owned(format!("{key}.{member}"))
        })
    }

    /// `path` written with `::` after the namespaces that its leading dotted
    /// segments name, as `Sample::Shape.area` for `Sample.Shape.area`, and
    /// `Sample::Point` for the record `Sample.Point.Point`.
    pub(in crate::check) fn namespace_spelling(
        &self,
        requester: &str,
        path: &str,
    ) -> Option<String> {
        if path.contains(':') {
            return None;
        }
        let segments: Vec<&str> = path.split('.').collect();
        (1..segments.len()).find_map(|end| {
            let module = segments[..=end].join("::");
            let key = self
                .namespace_path(requester, &segments[..end].join("::"))
                .and_then(|_| self.module_path(requester, &module))?;
            let mut members = &segments[end + 1..];
            if members.len() == 1
                && members[0] == segments[end]
                && self.type_kind(&format!("{key}.{}", members[0])).is_some()
            {
                members = &[];
            }
            Some(
                std::iter::once(module.as_str())
                    .chain(members.iter().copied())
                    .collect::<Vec<_>>()
                    .join("."),
            )
        })
    }

    /// How source code names the key-qualified declaration `qualified`: its
    /// module's full name, then `.` and the declaration, as `Sample::Point.distance`.
    pub(in crate::check) fn spelling(&self, qualified: &str) -> String {
        match qualified.rsplit_once('.') {
            Some((key, member)) => format!("{}.{member}", self.module_display(key)),
            None => qualified.to_owned(),
        }
    }

    /// `spelling` for a type: a type named after its module has the module's
    /// full name, as `Sample::Point`.
    ///
    /// Its package and version follow a type of a package that shares its namespace with
    /// another loaded package (E30), as in `type_display`.
    pub(in crate::check) fn type_spelling(&self, qualified: &str) -> String {
        let written = match qualified.rsplit_once('.') {
            Some((key, name)) if module_stem(key) == name => self.module_display(key),
            _ => self.spelling(qualified),
        };
        written + &crate::package::package_note(qualified)
    }

    /// `module_display` as code in `requester` writes the module. With several packages (E30)
    /// it is the name that the module has in sight of the requester's package, whose manifest
    /// may give the module's package another namespace; a message that tells how to qualify a
    /// name writes it so.
    fn module_display_from(&self, requester: &str, key: &str) -> String {
        let written = self.package(requester).and_then(|package| {
            let modules = &self.packages[package].modules;
            modules
                .iter()
                .find_map(|(full, module)| (module == key).then_some(full))
        });
        written.map_or_else(|| self.module_display(key), |full| namespace_display(full))
    }

    /// `spelling` as code in `requester` writes it (`module_display_from`).
    fn spelling_from(&self, requester: &str, qualified: &str) -> String {
        match qualified.rsplit_once('.') {
            Some((key, member)) => {
                format!("{}.{member}", self.module_display_from(requester, key))
            }
            None => qualified.to_owned(),
        }
    }

    /// `type_spelling` as code in `requester` writes it. With several packages the written
    /// name alone tells the type, so no package follows it.
    fn type_spelling_from(&self, requester: &str, qualified: &str) -> String {
        if self.package(requester).is_none() {
            return self.type_spelling(qualified);
        }
        match qualified.rsplit_once('.') {
            Some((key, name)) if module_stem(key) == name => {
                self.module_display_from(requester, key)
            }
            _ => self.spelling_from(requester, qualified),
        }
    }

    /// What kind of type the key-qualified `qualified` names, if any.
    pub(in crate::check) fn type_kind(&self, qualified: &str) -> Option<&'static str> {
        if self.records.contains_key(qualified) {
            Some("record")
        } else if self.unions.contains_key(qualified) {
            Some("union")
        } else if self.handles.contains_key(qualified) {
            Some("extern type")
        } else if self.type_aliases.contains_key(qualified) {
            Some("type alias")
        } else {
            None
        }
    }

    /// Rejects a type path that repeats its module's name, as
    /// `Sample::Point.Point`: a type named after its module has the module's
    /// full name, `Sample::Point`.
    pub(in crate::check) fn check_module_type(
        &self,
        requester: &str,
        path: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let Some((written, name)) = path.rsplit_once('.') else {
            return Ok(());
        };
        if path.starts_with(KEY_PATH)
            || written.contains('.')
            || written.rsplit("::").next() != Some(name)
        {
            return Ok(());
        }
        match self
            .module_path(requester, written)
            .and_then(|key| self.type_kind(&format!("{key}.{name}")))
        {
            Some(kind) => Err(Self::repeated_module(path, kind, name, written, span)),
            None => Ok(()),
        }
    }

    pub(in crate::check) fn repeated_module(
        path: &str,
        kind: &str,
        name: &str,
        written: &str,
        span: Span,
    ) -> Diagnostic {
        Diagnostic::of(
            DiagnosticKind::RepeatedModuleName,
            format!(
                "'{path}' repeats the module name; the {kind} '{name}' shares its module's name, so write '{written}'"
            ),
            span,
        )
    }

    /// The full name of the module `key` as source code writes it.
    pub(in crate::check) fn module_display(&self, key: &str) -> String {
        let stem = key.rsplit('.').next().unwrap_or(key);
        match self.module_namespaces.get(key).map(String::as_str) {
            None | Some("") => namespace_display(key),
            Some(namespace) => namespace_display(&format!("{namespace}.{stem}")),
        }
    }

    /// The computation builder that `name` names from `requester`: a builder module's name, which
    /// may be qualified by namespaces, or one of its `@alias` names. An alias is another spelling
    /// of its builder's name, so it is in sight wherever that name is. User builders take an alias
    /// before std ones, as for declarations, and the opt-in rule for std types does not apply: an
    /// opt-in std builder is reached through its alias once the program writes it (D-43).
    pub(in crate::check) fn builder_name(&self, requester: &str, name: &str) -> BuilderName<'_> {
        if let Some(key) = self
            .module_path(requester, name)
            .filter(|key| self.builders.contains_key(*key))
        {
            return BuilderName::Builder(key);
        }
        // An alias is a lowercase word. The lexer reads `::` before one as list cons, so no
        // namespace path leads to it; a builder's own name does.
        let Some(candidates) = self.builder_aliases.get(name) else {
            return BuilderName::Missing;
        };
        for tier in self.tiers(requester) {
            let visible: Vec<&str> = candidates
                .iter()
                .map(String::as_str)
                .filter(|key| self.origin(key) == *tier && self.builder_in_sight(requester, key))
                .collect();
            match visible.as_slice() {
                [] => {}
                [key] => return BuilderName::Builder(key),
                _ => return BuilderName::Ambiguous(visible),
            }
        }
        BuilderName::Missing
    }

    /// Whether the bare name of the builder module `key` is in sight of `requester`: it names
    /// `key`, or several `using` namespaces hold a module of that name and `key` is one of them.
    /// The second case keeps same-named builders of two namespaces from hiding each other's alias.
    pub(in crate::check) fn builder_in_sight(&self, requester: &str, key: &str) -> bool {
        let stem = module_stem(key);
        match self.module_path(requester, stem) {
            Some(found) => found == key,
            None => self.module_usings.get(requester).is_some_and(|namespaces| {
                self.imported(requester, namespaces, stem)
                    .any(|found| found == key)
            }),
        }
    }

    /// Whether `name {}` is an empty computation expression, not an empty record: `name` is a
    /// builder or an alias in sight, or a lowercase word that no record is named, which can only
    /// be an alias that nobody declared (`computation::lower` says so).
    pub(in crate::check) fn empty_block_is_computation(&self, requester: &str, name: &str) -> bool {
        !matches!(self.builder_name(requester, name), BuilderName::Missing)
            || (name.starts_with(|first: char| first.is_ascii_lowercase())
                && !self.record_aliases.get(name).is_some_and(|records| {
                    records.iter().any(|qualified| {
                        qualified.rsplit_once('.').is_some_and(|(owner, _)| {
                            self.searchable(requester, owner)
                                && self.in_sight_module(requester, owner)
                        })
                    })
                }))
    }

    /// The error for an alias that several builders in sight of `requester` declare.
    pub(in crate::check) fn ambiguous_alias(
        &self,
        requester: &str,
        written: &str,
        keys: &[&str],
        span: Span,
    ) -> Diagnostic {
        let builders = keys
            .iter()
            .map(|key| format!("'{}'", self.module_display_from(requester, key)))
            .collect::<Vec<_>>()
            .join(", ");
        Diagnostic::of(
            DiagnosticKind::AmbiguousBuilderAlias,
            format!(
                "builder alias '{written}' is ambiguous: the builders {builders} declare it; write the name of the builder you mean, or rename an alias"
            ),
            span,
        )
    }

    /// Chooses among same-named declarations of other modules, one tier of
    /// module origins at a time. Private declarations neither resolve nor
    /// make a name ambiguous.
    pub(in crate::check) fn choose<'m, T: Copy>(
        &self,
        requester: &str,
        candidates: &[T],
        module: impl Fn(T) -> &'m str,
        visible: impl Fn(T) -> bool,
    ) -> Choice<T> {
        let mut hidden = None;
        let user = self.origin(requester) == ModuleOrigin::User;
        let package = self.package(requester);
        for (rank, tier) in (1..).zip(self.tiers(requester)) {
            let declared: Vec<T> = candidates
                .iter()
                .copied()
                .filter(|candidate| {
                    let module = module(*candidate);
                    self.origin(module) == *tier
                        // User code names the declarations of an opt-in std module only
                        // qualified, so loading it never changes a bare name (D-40).
                        && !(user && *tier == ModuleOrigin::Std && crate::stdlib::is_opt_in(module))
                        // E30: the declarations of a dependency's dependency are out of sight.
                        && package.is_none_or(|package| self.in_sight(package, module))
                })
                .collect();
            let shown: Vec<T> = declared
                .iter()
                .copied()
                .filter(|candidate| visible(*candidate))
                .collect();
            match shown.as_slice() {
                [candidate] => return Choice::Found(*candidate, rank),
                [] => hidden = hidden.or(declared.first().copied()),
                _ => return Choice::Ambiguous(shown, rank),
            }
        }
        hidden.map_or(Choice::Missing, Choice::Hidden)
    }

    /// Classifies an applied name. The better-ranked meaning wins, and a
    /// class and a record or union type of equal rank are ambiguous rather
    /// than silently preferring either meaning.
    pub(in crate::check) fn type_head(
        &self,
        module: &str,
        head: &Ident,
    ) -> Result<TypeHead<'_>, Diagnostic> {
        self.check_type_path(module, &head.text, head.span)?;
        let class = self.class_choice(module, &head.text);
        let named = self.type_choice(module, &head.text);
        let (class_rank, type_rank) = (class.rank(), named.rank());
        if class_rank.is_some() && (type_rank.is_none() || class_rank < type_rank) {
            return self
                .class_result(module, class, &head.text, head.span)
                .map(|_| TypeHead::Class);
        }
        if type_rank.is_some() && (class_rank.is_none() || type_rank < class_rank) {
            return self
                .type_result(module, named, &head.text, head.span)
                .map(TypeHead::Type);
        }
        match (class, named) {
            (Choice::Found(..), Choice::Found(named, _)) => Err(Diagnostic::of(
                DiagnosticKind::AmbiguousName,
                format!(
                    "'{}' names both a type class and the {} type '{}'; qualify the {} type or rename one of them",
                    head.text,
                    named.kind(),
                    self.type_spelling(&named.info().name),
                    named.kind()
                ),
                head.span,
            )),
            (class @ Choice::Ambiguous(..), _) => self
                .class_result(module, class, &head.text, head.span)
                .map(|_| TypeHead::Class),
            (_, named @ (Choice::Ambiguous(..) | Choice::Hidden(_))) => self
                .type_result(module, named, &head.text, head.span)
                .map(TypeHead::Type),
            _ if self.removed_qualified(module, &head.text).is_some() => {
                let (written, name) = head.text.rsplit_once('.').expect("a qualified name");
                let (removed, replacement) = self
                    .removed_written(module, written, name, head.span, &|_| false)
                    .expect("a removed name");
                // The name that replaced it resolves in its place, and the `E1040` waits in
                // `renamed`, so that one analysis finds every use of the old names.
                let Some(text) = replacement else {
                    return Err(removed);
                };
                let replaced = Ident {
                    text,
                    span: head.span,
                    provenance: head.provenance,
                };
                match self.type_head(module, &replaced) {
                    Ok(TypeHead::Type(named)) => {
                        let mut renamed = self.renamed.lock().expect("renamed names");
                        if !renamed.iter().any(|known| known.span == removed.span) {
                            renamed.push(removed);
                        }
                        Ok(TypeHead::Type(named))
                    }
                    _ => Err(removed),
                }
            }
            // TZ12: `Task<T>` was a builtin type; a program that defines its own `Task` has it above.
            _ if head.text == "Task" => Err(Diagnostic::of(
                DiagnosticKind::RemovedTaskType,
                "the type 'Task' was removed",
                head.span,
            )
            .with_help(
                "return the value directly; to run work concurrently, use 'tzroutine { ... }'",
            )),
            // TZ13: `Async<T>` was the std type `Async.Async`, reached by its bare name.
            _ if head.text == "Async" => Err(self
                .removed_async_type(module, &head.text, head.span)
                .expect("the bare name")),
            _ => {
                let mut error = Diagnostic::of(
                    DiagnosticKind::UnknownTypeName,
                    format!(
                        "unknown type class, record type, or union type '{}'; {}",
                        head.text,
                        self.namespace_spelling(module, &head.text).map_or_else(
                            || "declare it or check the spelling".to_owned(),
                            |spelling| format!(
                                "join namespaces and modules with '::', as in '{spelling}'"
                            )
                        )
                    ),
                    head.span,
                );
                if let Some(help) = self.out_of_scope_type_help(module, &head.text) {
                    error = error.with_help(help);
                } else if let Some((help, declared)) =
                    self.excluded_cfg_help(module, &head.text, true)
                {
                    error.fixes.clear();
                    error = error.with_help(help).related(
                        RelatedRole::DeclaredHere,
                        "declared here",
                        declared,
                    );
                }
                Err(error)
            }
        }
    }

    pub(in crate::check) fn record(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        match self.named_type(module, name, span)? {
            NamedType::Record(info) => Ok(info.id),
            NamedType::Union(info) => Err(Diagnostic::of(
                DiagnosticKind::NotARecordType,
                format!(
                    "'{name}' names the union type '{}', not a record type; construct or match it with its cases",
                    self.type_spelling(&info.name)
                ),
                span,
            )),
            NamedType::Alias(info) => Err(Diagnostic::of(
                DiagnosticKind::NotARecordType,
                format!(
                    "'{}' is a type alias; use the original record name to construct or match a value",
                    self.type_spelling(&info.name)
                ),
                span,
            )),
            NamedType::Handle(info) => Err(Diagnostic::of(
                DiagnosticKind::NotARecordType,
                format!(
                    "'{name}' names the extern type '{}', not a record type; host handles have no fields and cannot be constructed",
                    self.type_spelling(&info.name)
                ),
                span,
            )),
        }
    }

    /// Resolves a record or union type name: the requester's own declaration,
    /// then an exact qualified name or the type of the module that the name
    /// names, then the unique visible declaration of user modules and then of
    /// std modules.
    pub(in crate::check) fn named_type(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<NamedType<'_>, Diagnostic> {
        let choice = self.type_lookup(module, name, span)?;
        if matches!(choice, Choice::Missing)
            && let Some(spelling) = self.namespace_spelling(module, name)
        {
            return Err(Diagnostic::of(
                DiagnosticKind::UnknownTypeName,
                format!(
                    "unknown record, union, or type alias '{name}'; join namespaces and modules with '::', as in '{spelling}'"
                ),
                span,
            ));
        }
        let missing = matches!(choice, Choice::Missing);
        self.type_result(module, choice, name, span)
            .map_err(|unknown| {
                if missing {
                    let unknown =
                        find::with_suggestions(unknown, name, span, &self.type_pool(module));
                    match self.out_of_scope_type_help(module, name) {
                        Some(help) => unknown.with_help(help),
                        None => match self.excluded_cfg_help(module, name, true) {
                            Some((help, declared)) => {
                                let mut unknown = unknown;
                                unknown.fixes.clear();
                                unknown.with_help(help).related(
                                    RelatedRole::DeclaredHere,
                                    "declared here",
                                    declared,
                                )
                            }
                            None => unknown,
                        },
                    }
                } else {
                    unknown
                }
            })
    }

    /// The lookup behind `named_type`: the checks of the path, then the choice. `named_type`
    /// returns `Ok` exactly for `Ok(Choice::Found(..))`; its errors add the message and the
    /// suggestions of a missing name.
    pub(in crate::check) fn type_lookup(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<Choice<NamedType<'_>>, Diagnostic> {
        self.check_type_path(module, name, span)?;
        Ok(self.type_choice(module, name))
    }

    /// The type for which `named_type` returns `Ok`, and `None` where it returns an error, without
    /// building that error: the private reachability of `unused_private` looks up every type
    /// name of every function, std included, and most of them (`i64`, type variables) name no
    /// declared type (PB08 O1).
    pub(in crate::check) fn quiet_named_type(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Option<NamedType<'_>> {
        match self.type_lookup(module, name, span) {
            Ok(Choice::Found(named, _)) => Some(named),
            _ => None,
        }
    }

    /// `check_path` for a type name. A bare name is also a module name, so
    /// `using` declarations can make it ambiguous unless the requester
    /// declares that type or class, or it is a built-in class.
    pub(in crate::check) fn check_type_path(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if name.contains(['.', ':']) {
            if let Some(owner) = name.strip_suffix(".Methods")
                && !self.com.is_empty()
                && self.com_interface(module, owner, span).is_some()
            {
                return Ok(());
            }
            self.check_path(module, name, span)?;
            return self.check_module_type(module, name, span);
        }
        let own = format!("{module}.{name}");
        if self.records.contains_key(&own)
            || self.unions.contains_key(&own)
            || self.type_aliases.contains_key(&own)
            || self.handles.contains_key(&own)
            || self.classes.contains(&own)
            || self.classes.contains(name)
        {
            return Ok(());
        }
        self.check_module(module, name, span)
    }

    /// M02, M03: the qualified name of the `extern class`, `extern category` or `extern protocol`
    /// that `path` names from `module`, when it names one: the owner of `path.member`.
    pub(in crate::check) fn objc_class(
        &self,
        module: &str,
        path: &str,
        span: Span,
    ) -> Option<String> {
        if self.objc.is_empty() {
            return None;
        }
        // A category is no type: its own module names it bare, another one with the module.
        if let Some(own) = own_key(module, path)
            && self.objc.categories.contains_key(&own)
        {
            return Some(own);
        }
        if let Some(canonical) = self.declaration_key(module, path)
            && let Some(category) = self.objc.categories.get(canonical.as_ref())
            && let Some((owner, _)) = category.name.rsplit_once('.')
            && (category.public || owner == module)
            && self.in_sight_module(module, owner)
            && self.searchable_path(module, &canonical)
        {
            return Some(canonical.into_owned());
        }
        match self.quiet_named_type(module, path, span)? {
            NamedType::Handle(info)
                if (self.objc.classes.contains_key(&info.name)
                    || self.objc.protocols.contains_key(&info.name))
                    && info.visible_from(module) =>
            {
                Some(info.name.clone())
            }
            _ => None,
        }
    }

    /// W25: the qualified name of the `extern interface` that `path` names from `module`.
    pub(in crate::check) fn com_interface(
        &self,
        module: &str,
        path: &str,
        span: Span,
    ) -> Option<String> {
        if self.com.is_empty() {
            return None;
        }
        match self.quiet_named_type(module, path, span)? {
            NamedType::Handle(info)
                if self.com.interfaces.contains_key(&info.name) && info.visible_from(module) =>
            {
                Some(info.name.clone())
            }
            _ => None,
        }
    }

    /// C20: the qualified name of the companion `<Name>Soa` record that `path` names from `module`.
    pub(in crate::check) fn soa_container(
        &self,
        module: &str,
        path: &str,
        span: Span,
    ) -> Option<String> {
        if self.soa_containers.is_empty() {
            return None;
        }
        match self.quiet_named_type(module, path, span)? {
            NamedType::Record(info)
                if self.soa_containers.contains(&info.name) && info.visible_from(module) =>
            {
                Some(info.name.clone())
            }
            _ => None,
        }
    }

    /// A60: the qualified name of an `@newtype` or refined transparent alias that `path` names from `module`.
    pub(in crate::check) fn newtype_container(
        &self,
        module: &str,
        path: &str,
        span: Span,
    ) -> Option<String> {
        if self.newtype_containers.is_empty() {
            return None;
        }
        match self.quiet_named_type(module, path, span)? {
            NamedType::Record(info) | NamedType::Alias(info)
                if self.newtype_containers.contains(&info.name) && info.visible_from(module) =>
            {
                Some(info.name.clone())
            }
            _ => None,
        }
    }

    pub(in crate::check) fn type_choice(&self, module: &str, name: &str) -> Choice<NamedType<'_>> {
        // M01, W25: `ObjC.*` and `Com.IUnknown` belong to built-in modules, resolved directly.
        let builtin = name.strip_prefix(KEY_PATH).unwrap_or(name);
        if matches!(
            builtin,
            crate::syntax::OBJC_OBJECT
                | crate::syntax::OBJC_CLASS
                | crate::syntax::OBJC_SEL
                | crate::syntax::OBJC_EXCEPTION
                | crate::syntax::COM_IUNKNOWN
        ) && let Some(info) = self.handles.get(builtin)
        {
            return Choice::Found(NamedType::Handle(info), 0);
        }
        if let Some(own) = own_key(module, name) {
            if let Some(info) = self.records.get(&own) {
                return Choice::Found(NamedType::Record(info), 0);
            }
            if let Some(info) = self.unions.get(&own) {
                return Choice::Found(NamedType::Union(info), 0);
            }
            if let Some((info, _)) = self.type_aliases.get(&own) {
                return Choice::Found(NamedType::Alias(info), 0);
            }
            if let Some(info) = self.handles.get(&own) {
                return Choice::Found(NamedType::Handle(info), 0);
            }
        }
        // W26: `I.Methods` / `Module.I.Methods` resolves with the same visibility as `I.method`.
        if let Some(owner) = name.strip_suffix(".Methods")
            && !self.com.is_empty()
        {
            match self.type_choice(module, owner) {
                Choice::Found(NamedType::Handle(info), rank)
                    if self.com.interfaces.contains_key(&info.name) =>
                {
                    let methods_key = format!("{}.Methods", info.name);
                    if let Some(rec) = self.records.get(&methods_key) {
                        return if info.visible_from(module) {
                            Choice::Found(NamedType::Record(rec), rank)
                        } else {
                            Choice::Hidden(NamedType::Record(rec))
                        };
                    }
                }
                Choice::Hidden(NamedType::Handle(info))
                    if self.com.interfaces.contains_key(&info.name) =>
                {
                    let methods_key = format!("{}.Methods", info.name);
                    if let Some(rec) = self.records.get(&methods_key) {
                        return Choice::Hidden(NamedType::Record(rec));
                    }
                }
                _ => {}
            }
        }
        let exact = |qualified: &str| {
            self.records
                .get(qualified)
                .map(NamedType::Record)
                .or_else(|| self.unions.get(qualified).map(NamedType::Union))
                .or_else(|| self.handles.get(qualified).map(NamedType::Handle))
                .or_else(|| {
                    self.type_aliases
                        .get(qualified)
                        .map(|(info, _)| NamedType::Alias(info))
                })
                .map(|named| {
                    if named.info().visible_from(module) {
                        Choice::Found(named, 0)
                    } else {
                        Choice::Hidden(named)
                    }
                })
        };
        if let Some(canonical) = self.declaration_key(module, name)
            && self.searchable_path(module, &canonical)
            && let Some(choice) = exact(&canonical)
        {
            return choice;
        }
        // A path to a module names the type that shares the module's name, whose
        // full name it is: `Sample::Point` is the record `Point` of the module
        // `Sample::Point`, and a bare `Maybe` is the std union even when another
        // module declares a `Maybe`. It ranks with its module's origin ahead of
        // the search below; private types keep that search.
        if !name.contains('.')
            && let Some(key) = self.module_path(module, name)
            && self.searchable(module, key)
            && let Some(choice) = exact(&format!("{key}.{}", module_stem(key)))
        {
            if name.contains("::") {
                return choice;
            }
            if let Choice::Found(named, _) = choice {
                let origin = self.origin(key);
                let tier = self.tiers(module).iter().position(|tier| *tier == origin);
                return Choice::Found(named, 1 + tier.unwrap_or(0) as u8);
            }
        }
        let candidates: Vec<NamedType<'_>> = self
            .record_aliases
            .get(name)
            .into_iter()
            .flatten()
            .map(|qualified| NamedType::Record(&self.records[qualified]))
            .chain(
                self.union_aliases
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(|qualified| NamedType::Union(&self.unions[qualified])),
            )
            .chain(
                self.handle_aliases
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(|qualified| NamedType::Handle(&self.handles[qualified])),
            )
            .chain(
                self.type_alias_names
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(|qualified| NamedType::Alias(&self.type_aliases[qualified].0)),
            )
            .collect();
        self.choose(
            module,
            &candidates,
            |named| named.info().module.as_str(),
            |named| named.info().visible_from(module),
        )
    }

    pub(in crate::check) fn type_result<'n>(
        &self,
        module: &str,
        choice: Choice<NamedType<'n>>,
        name: &str,
        span: Span,
    ) -> Result<NamedType<'n>, Diagnostic> {
        match choice {
            Choice::Found(named, _) => Ok(named),
            Choice::Hidden(named) => Err(named.info().private_error("type", span)),
            // TZ13: a type of the removed `Async` (`Async`, `Async.Operation`) is `E1040` here
            // too, where a record literal or a type without arguments looks it up.
            Choice::Missing => {
                Err(self
                    .removed_async_type(module, name, span)
                    .unwrap_or_else(|| {
                        Diagnostic::of(
                            DiagnosticKind::UnknownTypeName,
                            format!("unknown record, union, or type alias '{name}'"),
                            span,
                        )
                    }))
            }
            Choice::Ambiguous(visible, _) => {
                let kind = if visible
                    .iter()
                    .all(|named| matches!(named, NamedType::Record(_)))
                {
                    "record type"
                } else if visible
                    .iter()
                    .all(|named| matches!(named, NamedType::Union(_)))
                {
                    "union type"
                } else {
                    "type"
                };
                Err(Diagnostic::of(
                    DiagnosticKind::AmbiguousName,
                    format!(
                        "ambiguous {kind} '{name}'; qualify it as {}",
                        visible
                            .iter()
                            .map(|named| self.type_spelling_from(module, &named.info().name))
                            .collect::<Vec<_>>()
                            .join(" or ")
                    ),
                    span,
                ))
            }
        }
    }

    /// How source code in `module` writes the record, union or extern type `qualified` so that it
    /// names that declaration there, as `type_head` resolves a type name: as `Type::display`
    /// writes it, else by its full name (`std::Maybe` where `module` declares a `Maybe`). `None`
    /// when neither names it (A24, Copilot review round 5: the arm that a non-exhaustive match
    /// offers).
    pub(in crate::check) fn type_spelling_in(
        &self,
        module: &str,
        qualified: &str,
    ) -> Option<String> {
        let names = |spelling: &String| {
            self.check_type_path(module, spelling, Span::default())
                .is_ok()
                && match self.type_choice(module, spelling) {
                    // A class that ranks as high takes the name of an applied type.
                    Choice::Found(named, rank) => {
                        !matches!(named, NamedType::Alias(_))
                            && named.info().name == qualified
                            && self
                                .class_choice(module, spelling)
                                .rank()
                                .is_none_or(|class| rank < class)
                    }
                    _ => false,
                }
        };
        [type_display(qualified), self.type_spelling(qualified)]
            .into_iter()
            .find(names)
    }

    /// `type_spelling_in` for the class `key` of a `dyn` type, as `resolve_dyn` resolves it.
    pub(in crate::check) fn class_spelling_in(&self, module: &str, key: &str) -> Option<String> {
        let names = |spelling: &String| {
            self.check_path(module, spelling, Span::default()).is_ok()
                && matches!(self.class_choice(module, spelling), Choice::Found(found, _) if found == key)
        };
        [type_display(key), self.spelling(key)]
            .into_iter()
            .find(names)
    }

    /// Finds a class: a built-in class, the requester's own class, an exact
    /// qualified name, then the unique class of user modules and then of std
    /// modules. Classes have no visibility.
    pub(in crate::check) fn class_choice(&self, module: &str, name: &str) -> Choice<&str> {
        let builtin = !name.contains(['.', ':']);
        let exact = builtin.then(|| self.classes.get(name)).flatten();
        let exact = exact.or_else(|| own_key(module, name).and_then(|own| self.classes.get(&own)));
        let exact = exact.or_else(|| {
            self.declaration_key(module, name)
                .filter(|canonical| self.searchable_path(module, canonical))
                .and_then(|canonical| self.classes.get(canonical.as_ref()))
        });
        if let Some(class) = exact {
            return Choice::Found(class, 0);
        }
        let candidates: Vec<&str> = self
            .class_aliases
            .get(name)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        self.choose(
            module,
            &candidates,
            |class| class.rsplit_once('.').map_or("", |(module, _)| module),
            |_| true,
        )
    }

    pub(in crate::check) fn class_result<'n>(
        &self,
        module: &str,
        choice: Choice<&'n str>,
        name: &str,
        span: Span,
    ) -> Result<Option<&'n str>, Diagnostic> {
        match choice {
            Choice::Found(class, _) => Ok(Some(class)),
            Choice::Ambiguous(classes, _) => Err(Diagnostic::of(
                DiagnosticKind::AmbiguousName,
                format!(
                    "ambiguous type class '{name}'; qualify it as {}",
                    classes
                        .iter()
                        .map(|class| self.spelling_from(module, class))
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
                span,
            )),
            Choice::Hidden(_) | Choice::Missing => Ok(None),
        }
    }

    /// Resolves a class name to its key in `Classes::names`, or `None` when
    /// no class has the name.
    pub(in crate::check) fn class(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<Option<&str>, Diagnostic> {
        self.check_path(module, name, span)?;
        self.class_result(module, self.class_choice(module, name), name, span)
    }

    /// Resolves the std-origin record or union that a builtin scheme names.
    pub(in crate::check) fn std_type(
        &self,
        module: &str,
        name: &str,
        args: Box<[Type]>,
        span: Span,
    ) -> Result<Type, Diagnostic> {
        let qualified = format!("{module}.{name}");
        let std = self.modules.get(module) == Some(&ModuleOrigin::Std);
        let found = if !std {
            None
        } else if let Some(info) = self.records.get(&qualified) {
            Some((
                self.record_arities[info.id],
                Type::Record(info.id, args.clone()),
            ))
        } else {
            self.unions.get(&qualified).map(|info| {
                (
                    self.union_arities[info.id],
                    Type::Union(info.id, args.clone()),
                )
            })
        };
        match found {
            Some((arity, ty)) if arity == args.len() => Ok(ty),
            _ => Err(Diagnostic::of(
                DiagnosticKind::StdItemMissing,
                format!(
                    "this builtin needs the standard library type '{qualified}' with {} type argument(s)",
                    args.len()
                ),
                span,
            )),
        }
    }

    /// Resolves an unqualified case: the requester's own module first, then
    /// the unique visible case of user modules and then of std modules.
    pub(in crate::check) fn case(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Result<Option<&CaseInfo>, Diagnostic> {
        if let Some(case) = self.cases.get(&format!("{module}.{name}")) {
            return Ok(Some(case));
        }
        let candidates: Vec<&CaseInfo> = self
            .case_aliases
            .get(name)
            .into_iter()
            .flatten()
            .map(|qualified| &self.cases[qualified])
            .collect();
        match self.choose(
            module,
            &candidates,
            |case| case.info.module.as_str(),
            |case| case.info.visible_from(module),
        ) {
            Choice::Found(case, _) => Ok(Some(case)),
            Choice::Hidden(case) => Err(case.info.private_error("union case", span)),
            Choice::Missing => Ok(None),
            Choice::Ambiguous(visible, _) => Err(Diagnostic::of(
                DiagnosticKind::AmbiguousName,
                format!(
                    "ambiguous union case '{name}'; qualify it as {}",
                    visible
                        .iter()
                        .map(|case| self.spelling_from(module, &case.info.name))
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
                span,
            )),
        }
    }

    /// E20: the `E1002` of a bare `Module.member` that the requester's own `union Module` takes,
    /// with the hint at the std builtin `Module.member` when there is one (`Mutex.create`), as
    /// the std case gets its hint. A private builtin (`Channel.__release`) gets none.
    pub(in crate::check) fn std_function_hint(
        requester: &str,
        path: &str,
        mut error: Diagnostic,
        names: &Names,
    ) -> Diagnostic {
        // Only a public builtin, and only where `std::Module` names the std module (not a module
        // `Module` of a namespace `std` of the program).
        let Some((module, member)) = path.rsplit_once('.') else {
            return error;
        };
        if !member.starts_with("__")
            && names.origin(requester) == ModuleOrigin::User
            && qualified_builtin(path).is_some()
            && names.names_std_module(
                requester,
                &format!("{}::{module}", crate::stdlib::NAMESPACE),
                module,
            )
        {
            error.message.push_str(&format!(
                "; write '{}::{path}' for the standard library's function",
                crate::stdlib::NAMESPACE
            ));
        }
        error
    }

    /// Resolves `Union.Case` for a union declared in `module`.
    pub(in crate::check) fn union_case(
        &self,
        requester: &str,
        module: &str,
        union: &str,
        name: &str,
        span: Span,
    ) -> Result<Option<&CaseInfo>, Diagnostic> {
        if !self.searchable(requester, module) {
            return Ok(None);
        }
        let Some(info) = self.unions.get(&format!("{module}.{union}")) else {
            return Ok(None);
        };
        let case = self
            .cases
            .get(&format!("{module}.{name}"))
            .filter(|case| case.info.id == info.id)
            .ok_or_else(|| {
                Diagnostic::of(
                    DiagnosticKind::UnknownUnionCase,
                    format!("union '{}' has no case '{name}'", type_display(&info.name)),
                    span,
                )
            })?;
        case.info.require_visible("union case", requester, span)?;
        Ok(Some(case))
    }

    /// Resolves a case path: `Case`, `Module.Case`, the requester's own
    /// `Union.Case`, or `Module.Union.Case`, where `Module` may be a namespace
    /// path. A module's case comes before a case of the requester's own union
    /// that shares the module's name, which stays `Case` or `Module.Union.Case`
    /// with the requester's module. A std module comes after the requester's
    /// own declarations instead: its own `union Maybe` makes `Maybe.Some` its
    /// own case, and `std::Maybe.Some` names the std case. `None` means the
    /// path names no case, so a caller can try functions, fields, or recognizers.
    pub(in crate::check) fn case_path(
        &self,
        requester: &str,
        path: &str,
        span: Span,
    ) -> Result<Option<&CaseInfo>, Diagnostic> {
        self.check_path(requester, path, span)?;
        let source = path;
        if let Some(qualified) = path.strip_prefix(KEY_PATH) {
            let Some((prefix, name)) = qualified.rsplit_once('.') else {
                return Ok(None);
            };
            let Some((module, union)) = prefix.rsplit_once('.') else {
                return Ok(None);
            };
            return self.union_case(requester, module, union, name, span);
        }
        let start = path.rfind("::").map_or(0, |at| at + 2);
        if !path[start..].contains('.') {
            return self.case(requester, path, span);
        }
        let Some((key, member)) = self.member_path(requester, path) else {
            // No module starts the path, so only the requester's own `Union.Case` remains.
            return match path.split_once('.') {
                Some((union, name))
                    if !union.contains(':')
                        && !name.contains('.')
                        && self.unions.contains_key(&format!("{requester}.{union}")) =>
                {
                    // A builtin module that has no std file (`Routine`, `Int`, `Simd`) gets the
                    // hint of a std module's builtin too (E20).
                    self.union_case(requester, requester, union, name, span)
                        .map_err(|error| Self::std_function_hint(requester, path, error, self))
                }
                _ => Ok(None),
            };
        };
        if let Some((union, name)) = member.split_once('.') {
            if name.contains('.') {
                return Ok(None);
            }
            return match source
                .rsplit_once('.')
                .and_then(|(head, _)| head.rsplit_once('.'))
            {
                Some((written, _))
                    if module_stem(key) == union
                        && self.unions.contains_key(&format!("{key}.{union}")) =>
                {
                    Err(Self::repeated_module(
                        source,
                        "union",
                        union,
                        &format!("{written}.{name}"),
                        span,
                    ))
                }
                _ => self.union_case(requester, key, union, name, span),
            };
        }
        let full = format!("{key}.{member}");
        if self.origin(requester) == ModuleOrigin::User
            && self.origin(key) == ModuleOrigin::Std
            && source
                .split_once('.')
                .is_some_and(|(written, m)| written == key && !m.contains('.'))
            && self.unions.contains_key(&format!("{requester}.{key}"))
        {
            return self
                .union_case(requester, requester, key, member, span)
                .map_err(|mut error| {
                    if self.cases.contains_key(&full) {
                        // Only where `std::Module` names the std module (E20).
                        if self.names_std_module(
                            requester,
                            &format!("{}::{key}", crate::stdlib::NAMESPACE),
                            key,
                        ) {
                            error.message.push_str(&format!(
                                "; write '{}::{full}' for the standard library's case",
                                crate::stdlib::NAMESPACE
                            ));
                        }
                        error
                    } else {
                        Self::std_function_hint(requester, &full, error, self)
                    }
                });
        }
        let qualified = if self.searchable(requester, key) {
            let case = self.cases.get(&full);
            if let Some(case) = case {
                case.info.require_visible("union case", requester, span)?;
            }
            case
        } else {
            None
        };
        if qualified.is_some() {
            return Ok(qualified);
        }
        // The bare `Module.name` whose module has no such case is the requester's own
        // `Union.Case`, wherever the module's file is: the key of a module in a subdirectory
        // has a `.` (`Lib.Tools`), whose leading segments are not a module that the path wrote
        // (E21). `std::DataChannel.bounded` names the std module, whose function or builtin
        // the caller then finds (E20).
        let stem = module_stem(key);
        if source.split_once('.') == Some((stem, member)) {
            if !self.unions.contains_key(&format!("{requester}.{stem}")) {
                return Ok(None);
            }
            return match self.union_case(requester, requester, stem, member, span) {
                // The own union has no such case, and the module has the active pattern.
                Err(_) if self.has_active_pattern(requester, &full) => Ok(None),
                case => case,
            };
        }
        Ok(None)
    }

    pub(in crate::check) fn function(
        &self,
        requester: &str,
        qualified: &str,
        span: Span,
    ) -> Result<Option<usize>, Diagnostic> {
        if !self.searchable_path(requester, qualified) {
            return Ok(None);
        }
        let Some(info) = self.functions.get(qualified) else {
            return Ok(None);
        };
        info.require_visible("name", requester, span)?;
        Ok(Some(info.id))
    }

    /// The constant that `N` or `Module.N` refers to (A16, A45, A49), with its evaluated scalar
    /// value when it is an `i64` or `bool` compile-time constant.
    pub(crate) fn const_scalar(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Option<(usize, Option<const_type_expr::ConstScalarValue>)> {
        let qualified = if name.contains(['.', ':']) {
            self.declaration_key(module, name)?
        } else {
            std::borrow::Cow::Owned(format!("{module}.{name}"))
        };
        let id = self
            .function(module, &qualified, span)
            .ok()
            .flatten()
            .or_else(|| {
                let info = self.constant_names.get(qualified.as_ref())?;
                (self.searchable(module, &info.module)
                    && info.require_visible("name", module, span).is_ok())
                .then_some(info.id)
            })?;
        self.constants
            .contains(&id)
            .then(|| (id, self.const_scalars.get(&id).copied()))
    }

    /// Whether each parameter of a record, union, or alias is a length parameter (A16 Phase 2).
    pub(in crate::check) fn length_parameters(&self, named: NamedType<'_>) -> Vec<bool> {
        match named {
            NamedType::Record(info) => self.record_lengths[info.id].to_vec(),
            NamedType::Union(info) => self.union_lengths[info.id].to_vec(),
            NamedType::Alias(info) => self.type_aliases[&info.name]
                .1
                .parameters
                .iter()
                .map(|parameter| parameter.text.starts_with('#'))
                .collect(),
            NamedType::Handle(_) => Vec::new(),
        }
    }

    pub(in crate::check) fn member_function(
        &self,
        requester: &str,
        receiver: &Type,
        name: &str,
        types: &TypeContext<'_>,
        span: Span,
    ) -> Result<usize, Diagnostic> {
        let qualified_type = match receiver {
            Type::Record(id, _) => &types.records[*id].name,
            // An anonymous union (A24) has no declaring module of its own, like a tuple.
            Type::Union(id, _) if !self.is_anonymous_union(*id) => &types.unions[*id].name,
            _ => {
                return Err(Diagnostic::of(
                    DiagnosticKind::FunctionConstraintUnresolvable,
                    format!(
                        "{} has no declaring module for function constraint '#{name}'",
                        receiver.display(types)
                    ),
                    span,
                ));
            }
        };
        let (module, _) = qualified_type.rsplit_once('.').unwrap();
        let qualified = format!("{module}.{name}");
        self.function(requester, &qualified, span)?.ok_or_else(|| {
            Diagnostic::of(
                DiagnosticKind::FunctionConstraintUnsatisfied,
                format!(
                    "{} does not satisfy '#{name}': module '{}' has no function '{name}'",
                    receiver.display(types),
                    self.module_display(module)
                ),
                span,
            )
        })
    }

    pub(in crate::check) fn has_active_pattern(&self, requester: &str, qualified: &str) -> bool {
        self.searchable_path(requester, qualified) && self.active_patterns.contains_key(qualified)
    }

    pub(in crate::check) fn active_pattern(
        &self,
        requester: &str,
        name: &str,
        span: Span,
    ) -> Result<Option<(usize, ActiveCase)>, Diagnostic> {
        if let Some(own) = own_key(requester, name)
            && let Some((info, case)) = self.active_patterns.get(&own)
        {
            return Ok(Some((info.id, *case)));
        }
        if name.contains(['.', ':']) {
            self.check_path(requester, name, span)?;
            if let Some(qualified) = self.declaration_key(requester, name)
                && self.searchable_path(requester, &qualified)
                && let Some((info, case)) = self.active_patterns.get(qualified.as_ref())
            {
                info.require_visible("active pattern", requester, span)?;
                return Ok(Some((info.id, *case)));
            }
            return Ok(None);
        }
        let candidates: Vec<_> = self
            .active_aliases
            .get(name)
            .into_iter()
            .flatten()
            .map(|qualified| &self.active_patterns[qualified])
            .collect();
        match self.choose(
            requester,
            &candidates,
            |(info, _)| info.module.as_str(),
            |(info, _)| info.visible_from(requester),
        ) {
            Choice::Found((info, case), _) => Ok(Some((info.id, *case))),
            Choice::Ambiguous(candidates, _) => Err(Diagnostic::of(
                DiagnosticKind::AmbiguousName,
                format!(
                    "ambiguous active pattern '{name}'; qualify one of {}",
                    candidates
                        .iter()
                        .map(|(info, _)| self.spelling_from(requester, &info.name))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                span,
            )),
            Choice::Hidden((info, _)) => Err(info.private_error("active pattern", span)),
            Choice::Missing => Ok(None),
        }
    }
}

/// The table key of the requester's own declaration `name`. A qualified name has none:
/// `Shop` + `Vault.Secret` is the key of `Secret` of the module `Shop.Vault`.
fn own_key(module: &str, name: &str) -> Option<String> {
    (!name.contains(['.', ':'])).then(|| format!("{module}.{name}"))
}
