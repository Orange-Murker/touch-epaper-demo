use embedded_hal::i2c::I2c;

const TOUCH_I2C_ADDR: u8 = 0x38;

const FIRMWARE_ID: u8 = 0xA6;
const TOUCH1_X: u8 = 0x03;
const TOUCH2_X: u8 = 0x09;

#[derive(Debug)]
pub enum TouchError {
    I2CError,
}

pub enum TouchPoint {
    Point1,
    Point2,
}

#[derive(Debug, Default, PartialEq)]
pub enum TouchState {
    #[default]
    Unknown,
    PutDown,
    PutUp,
    Contact,
}

#[derive(Debug, Default)]
pub struct TouchData {
    pub state: TouchState,
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

impl<E> From<E> for TouchError
where
    E: embedded_hal::i2c::Error,
{
    fn from(_value: E) -> Self {
        Self::I2CError
    }
}

pub struct FT6336U<I: I2c> {
    i2c: I,
}

impl<I> FT6336U<I>
where
    I: I2c,
{
    pub fn new(i2c: I) -> Self {
        FT6336U { i2c }
    }

    pub fn read_firmware_id(&mut self) -> Result<u8, TouchError> {
        let mut buf = [0u8; 1];
        self.i2c
            .write_read(TOUCH_I2C_ADDR, &[FIRMWARE_ID], &mut buf)?;

        Ok(buf[0])
    }

    fn parse_touch_data(buf: &[u8; 4]) -> TouchData {
        let flag = buf[0] >> 6;

        let state = match flag {
            0b00 => TouchState::PutDown,
            0b01 => TouchState::PutUp,
            0b10 => TouchState::Contact,
            _ => TouchState::Unknown,
        };

        let x: u16 = ((buf[0] as u16 & 0xF) << 8) | buf[1] as u16;

        let id = buf[2] >> 4;

        let y = ((buf[2] as u16 & 0xF) << 8) | buf[3] as u16;

        TouchData { state, id, x, y }
    }

    pub fn read_touch(&mut self, touch_point: TouchPoint) -> Result<TouchData, TouchError> {
        let mut buf = [0u8; 4];

        let addr = match touch_point {
            TouchPoint::Point1 => TOUCH1_X,
            TouchPoint::Point2 => TOUCH2_X,
        };

        // Read the x and y touch data
        self.i2c.write_read(TOUCH_I2C_ADDR, &[addr], &mut buf)?;

        let touch_data = Self::parse_touch_data(&buf);

        Ok(touch_data)
    }
}
