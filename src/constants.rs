/// Speed of light in vaccum
pub const SPEED_OF_LIGHT: f64 = 299_792_458.0;

/// Earth's angular velocity (WGS84) [rad/s]
pub const EARTH_ANGULAR_VELOCITY: f64 = 7.292115e-5;

/// Sea level standard atmospheric pressure [hPa]
pub const STD_PRESSURE: f64 = 1013.25;

/// Sea level standard temperature [°C]
pub const STD_TEMPERATURE: f64 = 15.0;

/// Celsius to Kelvin offset [K]
pub const KELVIN_OFFSET: f64 = 273.15;

/// Standard thermic-barometric gradient coeficient [1/m]
pub const BAROMETRIC_LAPSE_RATE: f64 = 2.2557e-5;

/// Polytropic exponent of the standard barometric model
pub const BAROMETRIC_EXPONENT: f64 = 5.2568;

/// Saastamoinen hydrostatic base coeficient [m/hPa]
pub const SAASTAMOINEN_HYDRO_COEFF: f64 = 0.0022768;

/// Saastamoinen correction factor for gravity (latitude and height)
pub const SAASTAMOINEN_GRAVITY_CORR: f64 = 0.0026;

/// Factor de corrección altimétrica del componente hidrostático
/// Altimetric correction factor for the hydrostatic component
pub const SAASTAMOINEN_HEIGHT_CORR: f64 = 0.00028;

/// Empirical coeficient for the humid component (ZWD)
pub const SAASTAMOINEN_WET_COEFF: f64 = 0.00227;

/// Empirical constant for gas water (ZWD) [K/hPa]
pub const SAASTAMOINEN_WET_CONST: f64 = 1255.0;
