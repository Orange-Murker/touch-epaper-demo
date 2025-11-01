#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]

use core::cell::RefCell;

use critical_section::Mutex;
use defmt::info;
use embassy_executor::{Spawner, task};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::Timer;
use embedded_graphics::{
    image::Image,
    prelude::*,
    primitives::{Circle, PrimitiveStyle},
};
use embedded_hal_bus::spi::ExclusiveDevice;
use touch_epaper_demo::ft6336u::{FT6336U, TouchData, TouchPoint, TouchState};
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{Input, Level, Output},
    i2c::master::I2c,
    interrupt::Priority,
    interrupt::software::SoftwareInterruptControl,
    time::Rate,
    timer::timg::TimerGroup,
    {clock::CpuClock, spi::master::Spi},
};
use esp_rtos::embassy::InterruptExecutor;
use ssd1680::{
    color::{Black, White},
    driver::Ssd1680,
    prelude::*,
};
use static_cell::StaticCell;
use tinybmp::Bmp;

static TOUCH_BUF: Mutex<RefCell<Option<Display2in13>>> = Mutex::new(RefCell::new(None));
static NEEDS_REDRAW_SIGNAL: Signal<CriticalSectionRawMutex, RedrawCmd> = Signal::new();

use {esp_backtrace as _, esp_println as _};

extern crate alloc;

enum RedrawCmd {
    PartialRedraw,
    FullRedraw,
}

// This creates a default app-descriptor required by the esp-idf bootloader.
// For more information see: <https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/app_image_format.html#application-description>
esp_bootloader_esp_idf::esp_app_desc!();

fn draw_clear_button() {
    let bmp_data = include_bytes!("trash.bmp");

    let bmp = Bmp::from_slice(bmp_data).unwrap();

    let image = Image::new(&bmp, Point::zero());

    critical_section::with(|cs| {
        let mut touch_buf = TOUCH_BUF.borrow_ref_mut(cs);
        let touch_buf = touch_buf.as_mut().unwrap();
        image.draw(touch_buf).unwrap();
    });
}

#[task]
async fn touch_task(mut touch: FT6336U<I2c<'static, Blocking>>) {
    let style = PrimitiveStyle::with_fill(Black);
    let mut last_touch = TouchData::default();

    let fw_id = touch.read_firmware_id().unwrap();
    info!("Touch firmware ID: {:X}", fw_id);

    draw_clear_button();
    NEEDS_REDRAW_SIGNAL.signal(RedrawCmd::FullRedraw);

    loop {
        let points = [
            touch.read_touch(TouchPoint::Point1).unwrap(),
            touch.read_touch(TouchPoint::Point2).unwrap(),
        ];
        for touch in points {
            match touch.state {
                TouchState::PutDown | TouchState::Contact => {
                    if last_touch.x != touch.x || last_touch.y != touch.y {
                        let disp_x = 295 - touch.y as i32;
                        let disp_y = touch.x as i32;

                        if touch.state == TouchState::PutDown && disp_x <= 20 && disp_y <= 20 {
                            critical_section::with(|cs| {
                                let mut touch_buf = TOUCH_BUF.borrow_ref_mut(cs);
                                let touch_buf = touch_buf.as_mut().unwrap();
                                touch_buf.clear(White).unwrap();
                            });
                            draw_clear_button();
                            NEEDS_REDRAW_SIGNAL.signal(RedrawCmd::FullRedraw);
                        } else {
                            // info!("Touch at {}, {} ({}, {})", touch.x, touch.y, disp_x, disp_y);
                            let point = Circle::with_center(Point::new(disp_x, disp_y), 10)
                                .into_styled(style);

                            critical_section::with(|cs| {
                                let mut touch_buf = TOUCH_BUF.borrow_ref_mut(cs);
                                let touch_buf = touch_buf.as_mut().unwrap();
                                point.draw(touch_buf).unwrap();
                            });

                            NEEDS_REDRAW_SIGNAL.signal(RedrawCmd::PartialRedraw);
                        }
                    }
                    last_touch = touch;
                }
                _ => {}
            }
        }

        Timer::after_millis(30).await;
    }
}

#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    // generator version: 1.0.0

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    esp_alloc::heap_allocator!(#[unsafe(link_section = ".dram2_uninit")] size: 98767);

    let sw_int = SoftwareInterruptControl::new(peripherals.SW_INTERRUPT);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    info!("Embassy initialized!");

    // TODO: Spawn some tasks
    let _ = spawner;

    let mut delay = Delay::new();

    let output_config = esp_hal::gpio::OutputConfig::default();
    let input_config = esp_hal::gpio::InputConfig::default();
    let spi_config = esp_hal::spi::master::Config::default().with_frequency(Rate::from_mhz(10));
    let i2c_config = esp_hal::i2c::master::Config::default().with_frequency(Rate::from_khz(400));

    let i2c = I2c::new(peripherals.I2C0, i2c_config)
        .unwrap()
        .with_sda(peripherals.GPIO33)
        .with_scl(peripherals.GPIO32);

    let touch = FT6336U::new(i2c);

    let spi = Spi::new(peripherals.SPI2, spi_config)
        .unwrap()
        .with_miso(peripherals.GPIO19)
        .with_mosi(peripherals.GPIO23)
        .with_sck(peripherals.GPIO18);

    let cs = Output::new(peripherals.GPIO27, Level::High, output_config);

    let spi_device = ExclusiveDevice::new(spi, cs, delay).unwrap();

    let busy = Input::new(peripherals.GPIO13, input_config);
    let dc = Output::new(peripherals.GPIO14, Level::High, output_config);
    let rst = Output::new(peripherals.GPIO12, Level::High, output_config);

    let mut display = Ssd1680::new(spi_device, busy, dc, rst, &mut delay).unwrap();
    info!("Display initialised");

    let mut touch_buf = Display2in13::bw();
    touch_buf.set_rotation(DisplayRotation::Rotate270);
    let mut draw_buf = Display2in13::bw();
    draw_buf.set_rotation(DisplayRotation::Rotate270);

    critical_section::with(|cs| {
        TOUCH_BUF.borrow_ref_mut(cs).replace(touch_buf);
    });

    static EXECUTOR: StaticCell<InterruptExecutor<2>> = StaticCell::new();
    let executor = InterruptExecutor::new(sw_int.software_interrupt2);
    let executor = EXECUTOR.init(executor);

    let high_prio_spawner = executor.start(Priority::Priority3);
    high_prio_spawner.must_spawn(touch_task(touch));

    loop {
        let cmd = NEEDS_REDRAW_SIGNAL.wait().await;

        // Copy the buffer to not block the touch task
        critical_section::with(|cs| {
            let touch_buf = TOUCH_BUF.borrow_ref(cs);
            let touch_buf = touch_buf.as_ref().unwrap().buffer();
            draw_buf.get_mut_buffer().copy_from_slice(&touch_buf);
        });

        match cmd {
            RedrawCmd::PartialRedraw => {
                display.update_bw_frame(draw_buf.buffer()).unwrap();
                display.display_frame_partial(&mut delay).unwrap();
            }
            RedrawCmd::FullRedraw => {
                display.init(&mut delay).unwrap();
                display.update_bw_frame(draw_buf.buffer()).unwrap();
                display.display_frame(&mut delay).unwrap();
            }
        }
    }
}
