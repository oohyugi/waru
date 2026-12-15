use super::*;

impl Inspector {
    pub fn smoke_test(&self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            cx.update(|_window,cx| {
                let t = this.read_with(cx,|view,_| view.transform.get()).unwrap().expect("preview laid out");
                let position = point(px(t.x + 250. * t.scale),px(t.y + 300. * t.scale));
                this.update(cx,|view,cx| view.pick(&MouseDownEvent {
                    position, button: MouseButton::Left, modifiers: Modifiers::default(),
                    click_count: 1, first_mouse: false,
                },cx)).unwrap();
                this.read_with(cx,|view,_| {
                    assert_eq!(view.selected,Some(4),"preview picking selects the Unread node");
                    assert_eq!(view.candidates,vec![4,0],"overlap candidates include root");
                }).unwrap();
            }).unwrap();
            // Let the selected properties and overlay render before checking lifecycle behavior.
            cx.background_executor().timer(Duration::from_millis(300)).await;
            this.update(cx,|view,cx| {
                let current = view.snapshot.clone().unwrap();
                let json = serde_json::to_value(&view.tree().unwrap().nodes[4]).unwrap();
                assert_eq!(json["attributes"]["resource-id"],"waru.demo:id/filter_unread");
                view.select(3,false,cx);
                assert_eq!(view.selected,Some(3),"tree selection shares state with preview");
                view.stale = true;
                view.select(4,false,cx);
                assert_eq!(view.selected,Some(3),"stale snapshot blocks selection");
                let mut late = (*current).clone();
                late.request.generation = view.generation.saturating_sub(1);
                view.running = Some((late.request.clone(),Cancellation::default()));
                view.finish_capture(late,None,cx);
                assert!(Arc::ptr_eq(&current,view.snapshot.as_ref().unwrap()),"late completion cannot replace snapshot");
                assert!(view.running.is_none());
                view.stale = false;
                view.refresh(cx);
                assert_eq!(view.selected,None,"refresh clears snapshot-local selection");
            }).unwrap();
            cx.background_executor().timer(Duration::from_millis(200)).await;
            eprintln!("SMOKE PASS: preview picking, overlap selection, properties, tree selection, stale gating, late completion, refresh");
            cx.update(|_,cx|cx.quit()).unwrap();
        }).detach();
    }
}

impl Inspector {
    pub fn smoke_live(&self, serial: Option<String>, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window,async move|this,cx|{
            if let Some(serial) = serial {
                let deadline = Instant::now() + Duration::from_secs(30);
                while this.read_with(cx, |v,_| v.scanning).unwrap() {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    assert!(Instant::now() < deadline, "device discovery");
                }
                this.update(cx, |v,cx| {v.choose_device(serial,cx); if v.target_switch.is_none() && v.live.is_none() && !v.live_pending {v.start_live(cx);} }).unwrap();
            }
            let deadline=Instant::now()+Duration::from_secs(15);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let ready=this.read_with(cx,|v,_|v.live_frame.is_some()).unwrap();
                if ready{break;}assert!(Instant::now()<deadline,"native stream startup");
            }
            // App to test: the launcher apps are read with their labels.
            this.update(cx,|v,cx|v.load_apps(cx)).unwrap();
            let deadline=Instant::now()+Duration::from_secs(20);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let (loading,error)=this.read_with(cx,|v,_|(v.apps_loading,v.apps_error.clone())).unwrap();
                assert!(error.is_none(),"apps listed: {error:?}");
                if !loading{break;}assert!(Instant::now()<deadline,"apps listed in time");
            }
            this.read_with(cx,|v,_|{
                assert!(v.apps.iter().any(|(p,l)|p==if v.platform()==core::feature::Platform::Ios {"com.apple.Preferences"}else{"com.android.settings"}&&l=="Settings"),"{:?}",v.apps);
                assert!(v.record_app.is_none(),"smoke records from the current screen");
                eprintln!("[smoke] apps: {} launcher apps",v.apps.len());
            }).unwrap();
            this.update_in(cx,|v,window,cx|{
                // A scenario recording needs a scenario picked in Features.
                v.evidence_only=false;
                v.panel_tab=0;
                v.start_recording(window, cx);
                assert!(v.recording.is_none()&&!v.record_pending,"recording started without a scenario");
                assert!(v.panel_tab==1&&v.status.starts_with("Pick a scenario"),"missing scenario is not shown: {}",v.status);
                // A draft scenario in a new feature of the throwaway project.
                let project=v.active_project().cloned().expect("live smoke project");
                let feature=project.create_feature("Wiring smoke","Wiring only\nNo product behaviour is checked",&[v.platform()]).unwrap();
                let id=core::feature::FeatureFile::update(&feature.path,|f|f.doc.add_scenario("Wiring smoke — not a product test")).unwrap();
                v.selected_scenario=Some((feature.path.clone(),id));
                v.refresh_sessions();
                if v.platform() == core::feature::Platform::Ios {v.record_app=Some(("com.apple.Preferences".into(),"Settings".into()));}
                v.start_recording(window, cx);
            }).unwrap();
            let deadline=Instant::now()+Duration::from_secs(8);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if this.read_with(cx,|v,_|v.recording.is_some()).unwrap(){break;}
                assert!(Instant::now()<deadline,"recorder startup");
            }
            // Diagnostic: keep recording (with background element maps) while an
            // external script drives the device, to measure dump load.
            if let Some(secs)=std::env::var("WARU_SMOKE_HOLD_SECS").ok().and_then(|s|s.parse::<u64>().ok()){
                cx.background_executor().timer(Duration::from_secs(secs)).await;
            }
            let deadline=Instant::now()+Duration::from_secs(30);
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if this.read_with(cx,|v,_|!v.opening_app&&v.targets_ready()).unwrap(){break;}
                assert!(Instant::now()<deadline,"element map verified against the live screen");
            }
            // The preview is laid out when the window paints a live frame.
            let deadline=Instant::now()+Duration::from_secs(10);
            while this.read_with(cx,|v,_|v.transform.get().is_none()).unwrap(){
                assert!(Instant::now()<deadline,"live preview laid out");
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            this.update(cx,|v,cx|{
                // Assert mode: a click on a text element records a named expected result
                // and sends nothing to the device.
                let tree=v.action_tree.as_ref().map(|(t,..)|t.clone()).expect("element map");
                let frame=v.live_frame.clone().expect("live frame");
                let b=tree.nodes.iter().filter(|n|!n.attr("text").is_empty()||!n.attr("content-desc").is_empty()).filter_map(|n|n.bounds)
                    .find(|b|b.valid()&&b.intersects_image(frame.native_width,frame.native_height)&&b.top>frame.native_height as f32*0.08)
                    .expect("a text element on screen");
                let before=v.recording.as_ref().unwrap().session.events.len();
                let revision=v.input_revision;
                v.assert_mode=true;
                v.assert_at(((b.left+b.right)/2.) as i32,((b.top+b.bottom)/2.) as i32,cx);
                v.assert_mode=false;
                let events=&v.recording.as_ref().unwrap().session.events;
                let last=events.last().unwrap();
                assert_eq!(events.len(),before+1,"assert mode adds one event: {}",v.status);
                assert!(matches!(last.action,core::session::RecordedAction::AssertVisible));
                assert!(last.target.as_ref().and_then(core::scenario::Selector::from_candidate).is_some(),"assert names its element");
                assert!(v.input_revision==revision&&v.gesture.is_none(),"assert mode sends no input");
                assert_eq!(v.assert_marks.len(),1,"asserted element is marked on the preview");
                eprintln!("[smoke] live assert: {}",v.status);
                let t=v.transform.get().expect("live preview laid out");
                let pos=point(px(t.x+2.*t.scale),px(t.y+2.*t.scale));
                // No element map yet: the tap is held, not sent, until the map is ready.
                v.action_tree=None;
                let before=(v.input_revision,v.recording.as_ref().unwrap().session.events.len());
                v.pointer_down(&MouseDownEvent{position:pos,button:MouseButton::Left,modifiers:Modifiers::default(),click_count:1,first_mouse:false},cx);
                v.pointer_up(Some(&MouseUpEvent{position:pos,button:MouseButton::Left,modifiers:Modifiers::default(),click_count:1}),cx);
                assert!(v.held_tap.is_some(),"tap held while the element map is missing");
                assert_eq!((v.input_revision,v.recording.as_ref().unwrap().session.events.len()),before,"held tap not sent yet");
            }).unwrap();
            let deadline=Instant::now()+Duration::from_secs(6);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if this.read_with(cx,|v,_|v.held_tap.is_none()).unwrap(){break;}
                assert!(Instant::now()<deadline,"held tap released");
            }
            this.update(cx,|v,cx|{
                assert!(v.status.starts_with("Tap sent after mapping")||v.status.starts_with("Tap sent · "),"held tap waited for the map: {}",v.status);
                eprintln!("[smoke] held tap: {}",v.status);
                v.record_note("smoke note".into(),cx);
                v.refresh(cx);
            }).unwrap();
            let deadline=Instant::now()+Duration::from_secs(50);
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if this.read_with(cx,|v,_|v.running.is_none()&&!v.inspect_queued&&!v.tree_pending&&v.snapshot.is_some()).unwrap(){break;}
                assert!(Instant::now()<deadline,"inspection snapshot during recording");
            }
            this.update(cx,|v,cx|{
                let snapshot=v.snapshot.as_ref().expect("inspection capture");
                assert!(snapshot.screenshot.is_ok()&&snapshot.hierarchy.is_ok(),"complete Inspect capture while Live: {}",v.status);
                if let Some(tree)=v.tree() && let Some(id)=tree.nodes.iter().find(|n|!n.attr("text").is_empty()||!n.attr("content-desc").is_empty()).map(|n|n.id){v.select(id,false,cx);v.assert_visible(cx);}
                let has_tap=v.recording.as_ref().unwrap().session.events.iter().any(|e|matches!(e.action,core::session::RecordedAction::Tap{..}));
                assert!(has_tap,"pointer gateway records its tap");
                v.stop_recording(cx);
            }).unwrap();
            let deadline=Instant::now()+Duration::from_secs(12);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if this.read_with(cx,|v,_|!v.saving).unwrap(){break;}
                assert!(Instant::now()<deadline,"evidence finalization");
            }
            this.read_with(cx,|v,_|{
                let output=v.last_output.as_ref().expect("saved session directory");
                let session=v.last_session.as_ref().unwrap();
                // The steps went into the picked scenario, not next to the recording.
                let (path,id)=v.selected_scenario.clone().expect("scenario stays picked");
                assert_eq!(session.scenario.as_ref().map(|l|l.id.as_str()),Some(id.as_str()),"recording links its scenario");
                assert!(!output.join(waru_core::scenario::RECORDING_FEATURE).exists(),"no scenario file in the recording");
                let file=core::feature::FeatureFile::load(&path).unwrap();
                assert!(!file.doc.get(&id).unwrap().is_draft(),"recorded steps written: {}",v.status);
                if v.platform() == core::feature::Platform::Ios {
                    let scenario = file.runnable(&id).unwrap();
                    assert_eq!(scenario.apps["Settings"].ios.as_deref(),Some("com.apple.Preferences"));
                    assert!(scenario.apps["Settings"].android.is_none());
                    assert_eq!(session.scenario.as_ref().unwrap().platform,core::feature::Platform::Ios);
                }
                assert!(v.sessions.iter().any(|s|s.scenario_id.as_deref()==Some(id.as_str())),"recording listed under its scenario");
                assert_eq!(session.video_status,"complete","evidence video completed: {:?}",session.warnings);
                assert_eq!(session.result,"not_assessed");
                assert!(output.join("evidence.mp4").metadata().unwrap().len()>1000);
                assert_eq!(v.last_video().as_deref(),Some(output.join("evidence.mp4").as_path()),"Play video entry point targets saved evidence");
                for file in ["session.json","report.html","events.jsonl"]{assert!(output.join(file).is_file());}
                assert!(session.events.iter().any(|e|matches!(e.action,core::session::RecordedAction::AssertVisible)));
            }).unwrap();
            // Scenario editor: the saved file loads, an edit blocks Run until saved,
            // Save writes it and flags the unknown sentence.
            let deadline=Instant::now()+Duration::from_secs(10);
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                if this.read_with(cx,|v,_|v.scenario_saved.is_some()).unwrap(){break;}
                let state=this.read_with(cx,|v,_|(v.selected_scenario.clone(),v.scenario_reload,v.panel_tab,v.recording.is_some(),v.saving,v.status.clone())).unwrap();
                assert!(Instant::now()<deadline,"recorded scenario loads into the editor: {state:?}");
            }
            this.update_in(cx,|v,window,cx|{
                let (file,id)=v.selected_scenario.clone().unwrap();
                let saved=v.scenario_saved.clone().unwrap();
                assert_eq!(saved,core::feature::FeatureFile::load(&file).unwrap().doc.draft(&id).unwrap().compose());
                assert!(!v.scenario_dirty(cx),"loading is not an edit");
                assert!(!v.scenario_rows.steps.is_empty(),"steps load as rows");
                // Add a row with a sentence the runner does not know.
                let n=v.scenario_rows.steps.len();
                v.insert_row(scenario_editor::RowKind::Step,n,window,cx);
                v.scenario_rows.steps[n].update(cx,|s,cx|s.set_value("the user dances",window,cx));
                assert!(v.scenario_dirty(cx));
                assert!(matches!(v.scenario_draft(cx).check_steps()[n],core::scenario::RowCheck::Problem{..}));
                v.run_scenario(cx);
                assert!(v.replay.is_none()&&v.panel_tab==2,"unsaved edits block Run: {}",v.status);
                v.save_scenario(cx);
                assert!(!v.scenario_dirty(cx));
                let written=std::fs::read_to_string(&file).unwrap();
                assert!(written.contains(" the user dances\n"),"{written}");
                // Text mode carries the rows over and back.
                v.toggle_scenario_text(window,cx);
                assert_eq!(v.scenario_editor.read(cx).value().as_ref(),v.scenario_saved.as_deref().unwrap());
                assert!(!v.scenario_dirty(cx));
                v.toggle_scenario_text(window,cx);
                assert_eq!(v.scenario_rows.steps.len(),n+1);
                assert!(!v.scenario_dirty(cx));
            }).unwrap();
            // Run all: the feature's one scenario runs and its result is stored
            // per platform (the unknown sentence added above makes it fail).
            this.update(cx,|v,cx|{
                let (path,_)=v.selected_scenario.clone().unwrap();
                v.run_feature(&path,cx);
                assert!(v.run_all.is_some()&&v.replay_running(),"run all started: {}",v.status);
            }).unwrap();
            let deadline=Instant::now()+Duration::from_secs(120);
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                if this.read_with(cx,|v,_|v.run_all.is_none()&&!v.replay_running()).unwrap(){break;}
                assert!(Instant::now()<deadline,"run all finished");
            }
            this.read_with(cx,|v,_|{
                assert!(v.status.starts_with("Run all “Wiring smoke” finished"),"{}",v.status);
                let s=&v.features[0].scenarios[0];
                let android=s.on(v.platform()).unwrap();
                let run=android.last_run.as_ref().expect("run stored under runs/");
                assert!(run.path.to_string_lossy().contains("/runs/")&&run.fingerprint.is_some());
                assert!(!android.changed,"fresh run is not outdated");
                eprintln!("[smoke] run all: {}",v.status);
                eprintln!("LIVE SMOKE PASS: native frame, input gateway, recording, inspect/assert, exports, scenario edit, run all; output={}",v.last_output.as_ref().map(|o|o.display().to_string()).unwrap_or_default());
            }).unwrap();
            cx.update(|_,cx|cx.quit()).unwrap();
        }).detach();
    }
}
