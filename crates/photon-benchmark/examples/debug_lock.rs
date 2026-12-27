use photon_benchmark::sim::{Camera, LinearFrame, Optics};
use photon_codec::{PixelOrder, Profile};
use photon_decoder::{finder, sample::Sampler, Demodulator};
use photon_renderer::{TxOptions, TxSession};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: &str, d: f32| a.iter().position(|x| x == k).and_then(|i| a[i + 1].parse().ok()).unwrap_or(d);
    let mut o = Optics::nominal_4k();
    o.fill = get("--fill", o.fill);
    o.yaw_deg = get("--yaw", o.yaw_deg);
    o.blur_sigma = get("--blur", o.blur_sigma);
    o.white_level = get("--white", o.white_level);
    let tx = TxSession::from_memory(&[("a", &vec![3u8; 100_000])], &TxOptions { profile: Profile::by_name(&a.iter().position(|x| x == "--profile").map(|i| a[i + 1].clone()).unwrap_or("balanced".into())).unwrap(), session_id: Some(1), ..Default::default() }).unwrap();
    let l = tx.layout().clone();
    let (w, h) = (l.width as usize, l.height as usize);
    let mut px = vec![0u8; w * h * 4];
    tx.render(get("--frame", 0.0) as u32, &mut tx.scratch(), &mut px, w * 4);
    let mut cam = Camera::new(o, w, h);
    let img = cam.capture(&LinearFrame::from_pixels(&px, w, h, w * 4, PixelOrder::Bgra), (0.0, 0.0));
    let view = img.view();
    let s = Sampler::new(&view);
    let hm = *cam.homography();
    println!("scale {:.2}; true finder centres:", cam.scale());
    for (mx, my) in [(4.5, 4.5), (315.5, 4.5), (315.5, 175.5), (4.5, 175.5)] {
        let (u, v) = hm.apply(mx * 6.0, my * 6.0);
        println!("   ({u:.1},{v:.1})");
    }
    let c = finder::detect(&s);
    println!("{} candidates", c.len());
    for k in c.iter().take(10) {
        println!("   {k:?}");
    }
    let q = finder::quads(&c);
    println!("{} quads", q.len());
    for quad in &q {
        println!("   quad {:?}", quad.iter().map(|c| (c.x as i32, c.y as i32, c.module)).collect::<Vec<_>>());
    }
    let r = Demodulator::default().process(&view);
    println!("locked {} fid {}/{} tiles {}/{} scale {:.2} timing {:?}", r.locked, r.fiducials_ok, r.fiducials_total, r.tiles_ok, r.tiles_total, r.scale, r.timing);
}
