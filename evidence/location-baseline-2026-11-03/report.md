### Per class (target sources; mean over items)

gc = great-circle error of the template-matched direction (deg); lat = lateral-angle error; pol = polar-angle error (|lateral| <= 60 only); el = elevation error; FB = front/back flip rate; SD = log-spectral distance to the ideal render (dB, level-removed); |dITD| (us); ILD = RMS ILD error (dB); coh = linear coherence source->ears.

| class | system | n | gc | lat | pol | el | FB | SD | abs dITD | ILD | coh |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1_pan | bypass | 46 | 54.6 | 30.0 | 47.1 | 35.7 | 0.04 | 7.19 | 418 | 10.38 | 0.89 |
| 1_pan | upmix_on | 46 | 8.7 | 8.7 | 5.0 | 0.0 | 0.02 | 1.74 | 63 | 2.22 | 1.00 |
| 1_pan | upmix_off | 46 | 30.4 | 25.3 | 7.0 | 2.4 | 0.02 | 3.90 | 234 | 4.61 | 1.00 |
| 2_proxy | bypass | 14 | 64.6 | 20.6 | 69.6 | 35.7 | 0.43 | 7.06 | 316 | 9.01 | 0.75 |
| 2_proxy | upmix_on | 14 | 66.7 | 16.8 | 105.0 | 15.7 | 0.43 | 5.22 | 159 | 5.55 | 0.77 |
| 2_proxy | upmix_off | 14 | 76.9 | 18.4 | 86.9 | 12.9 | 0.50 | 5.76 | 176 | 5.55 | 0.82 |
| 3_binaural | bypass | 19 | 0.0 | 0.0 | 0.0 | 0.0 | 0.00 | 0.01 | 0 | 0.01 | 1.00 |
| 3_binaural | upmix_on | 19 | 37.1 | 9.2 | 41.8 | 13.2 | 0.16 | 4.16 | 111 | 3.39 | 0.98 |
| 3_binaural | upmix_off | 19 | 25.8 | 7.8 | 19.5 | 10.0 | 0.16 | 4.43 | 38 | 4.49 | 1.00 |
| 4_matrix | bypass | 15 | 66.8 | 29.8 | 72.1 | 55.3 | 0.07 | 6.37 | 337 | 8.55 | 0.93 |
| 4_matrix | upmix_on | 15 | 47.9 | 28.0 | 62.9 | 25.3 | 0.13 | 4.29 | 241 | 5.35 | 1.00 |
| 4_matrix | upmix_off | 15 | 52.5 | 23.1 | 52.1 | 28.0 | 0.07 | 4.47 | 220 | 5.47 | 1.00 |
| 5_mix | bypass | 12 | 34.1 | 19.0 | 26.1 | 24.2 | 0.00 | 3.26 | 237 | 3.49 | 0.42 |
| 5_mix | upmix_on | 12 | 32.2 | 14.7 | 35.7 | 15.8 | 0.25 | 4.39 | 158 | 6.29 | 0.35 |
| 5_mix | upmix_off | 12 | 32.4 | 21.1 | 9.8 | 11.7 | 0.08 | 4.65 | 212 | 6.39 | 0.42 |
| 6_moving | bypass | 4 | 31.5 | 18.1 | 28.0 | 22.0 | 0.03 | 3.29 | 230 | 3.72 | 0.84 |
| 6_moving | upmix_on | 4 | 23.9 | 10.3 | 29.6 | 8.1 | 0.11 | 3.58 | 92 | 4.31 | 0.74 |
| 6_moving | upmix_off | 4 | 32.9 | 21.8 | 21.1 | 9.0 | 0.10 | 4.91 | 183 | 6.68 | 0.87 |

### Ambience sources (decorrelated L/R beds in mixtures)

| system | mean IACC | mean abs ILD (dB) | mean abs ITD (us) |
|---|---|---|---|
| bypass | 0.02 | 39.9 | 411 |
| upmix_on | 0.48 | 7.5 | 559 |
| upmix_off | 0.86 | 8.2 | 315 |

### Per item / source: intended -> estimated direction (az, el), gc error, SD

| item | src | intended | bypass | upmix_on | upmix_off |
|---|---|---|---|---|---|
| pan_cp_lin_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| pan_cp_lin_az+10 | s | (10,0) | (0,90) gc 90 SD 4.3 | (10,0) gc 0 SD 0.1 | (5,20) gc 21 SD 3.4 |
| pan_cp_lin_az+20 | s | (20,0) | (5,20) gc 25 SD 4.3 | (20,0) gc 0 SD 0.2 | (5,0) gc 15 SD 3.8 |
| pan_cp_lin_az+30 | s | (30,0) | (6,30) gc 38 SD 4.4 | (30,0) gc 0 SD 0.2 | (10,0) gc 20 SD 4.2 |
| pan_cp_lin_az+45 | s | (45,0) | (10,20) gc 40 SD 5.0 | (45,0) gc 0 SD 0.3 | (15,0) gc 30 SD 4.5 |
| pan_cp_lin_az+60 | s | (60,0) | (15,-10) gc 46 SD 5.1 | (60,0) gc 0 SD 0.4 | (20,0) gc 40 SD 4.3 |
| pan_cp_lin_az+75 | s | (75,0) | (20,-10) gc 56 SD 5.9 | (75,0) gc 0 SD 0.4 | (25,0) gc 50 SD 5.1 |
| pan_cp_lin_az+90 | s | (90,0) | (100,-20) gc 22 SD 15.2 | (90,0) gc 0 SD 0.4 | (30,0) gc 60 SD 4.7 |
| pan_cp_lin_az-30 | s | (-30,0) | (-6,30) gc 38 SD 4.4 | (-30,0) gc 0 SD 0.2 | (-10,0) gc 20 SD 4.2 |
| pan_cp_lin_az-60 | s | (-60,0) | (-15,-10) gc 46 SD 5.1 | (-60,0) gc 0 SD 0.4 | (-20,0) gc 40 SD 4.3 |
| pan_cp_lin_az-90 | s | (-90,0) | (-64,-40) gc 46 SD 15.2 | (-90,0) gc 0 SD 0.4 | (-30,0) gc 60 SD 4.7 |
| pan_cp_sin_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| pan_cp_sin_az+10 | s | (10,0) | (0,90) gc 90 SD 4.2 | (15,0) gc 5 SD 0.9 | (5,0) gc 5 SD 3.5 |
| pan_cp_sin_az+20 | s | (20,0) | (6,30) gc 33 SD 4.1 | (30,0) gc 10 SD 1.6 | (10,0) gc 10 SD 3.8 |
| pan_cp_sin_az+30 | s | (30,0) | (10,20) gc 28 SD 4.1 | (45,0) gc 15 SD 2.3 | (15,0) gc 15 SD 3.6 |
| pan_cp_sin_az+45 | s | (45,0) | (15,-10) gc 31 SD 4.8 | (65,0) gc 20 SD 3.6 | (25,0) gc 20 SD 3.3 |
| pan_cp_sin_az+60 | s | (60,0) | (32,-40) gc 47 SD 6.1 | (80,0) gc 20 SD 3.5 | (25,0) gc 35 SD 3.8 |
| pan_cp_sin_az+75 | s | (75,0) | (51,-40) gc 45 SD 10.5 | (85,0) gc 10 SD 2.4 | (30,0) gc 45 SD 5.0 |
| pan_cp_sin_az+90 | s | (90,0) | (100,-20) gc 22 SD 15.2 | (90,0) gc 0 SD 0.4 | (30,0) gc 60 SD 4.7 |
| pan_cp_sin_az-30 | s | (-30,0) | (-10,20) gc 28 SD 4.1 | (-45,0) gc 15 SD 2.3 | (-15,0) gc 15 SD 3.6 |
| pan_cp_sin_az-60 | s | (-60,0) | (-32,-40) gc 47 SD 6.1 | (-80,0) gc 20 SD 3.5 | (-25,0) gc 35 SD 3.8 |
| pan_cp_sin_az-90 | s | (-90,0) | (-64,-40) gc 46 SD 15.2 | (-90,0) gc 0 SD 0.4 | (-30,0) gc 60 SD 4.7 |
| pan_lin_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| pan_lin_az+10 | s | (10,0) | (0,90) gc 90 SD 4.3 | (15,0) gc 5 SD 1.2 | (5,0) gc 5 SD 3.4 |
| pan_lin_az+20 | s | (20,0) | (5,20) gc 25 SD 4.2 | (25,0) gc 5 SD 0.8 | (10,0) gc 10 SD 3.8 |
| pan_lin_az+30 | s | (30,0) | (6,30) gc 38 SD 4.2 | (35,0) gc 5 SD 1.9 | (15,0) gc 15 SD 4.0 |
| pan_lin_az+45 | s | (45,0) | (12,30) gc 43 SD 4.8 | (55,0) gc 10 SD 2.1 | (20,0) gc 25 SD 3.9 |
| pan_lin_az+60 | s | (60,0) | (15,-10) gc 46 SD 5.1 | (70,0) gc 10 SD 3.0 | (25,0) gc 35 SD 4.0 |
| pan_lin_az+75 | s | (75,0) | (39,-40) gc 52 SD 6.6 | (80,0) gc 5 SD 1.4 | (30,0) gc 45 SD 5.0 |
| pan_lin_az+90 | s | (90,0) | (100,-20) gc 22 SD 15.2 | (90,0) gc 0 SD 0.4 | (30,0) gc 60 SD 4.7 |
| pan_lin_az-30 | s | (-30,0) | (-6,30) gc 38 SD 4.2 | (-35,0) gc 5 SD 1.9 | (-15,0) gc 15 SD 4.0 |
| pan_lin_az-60 | s | (-60,0) | (-15,-10) gc 46 SD 5.1 | (-70,0) gc 10 SD 3.0 | (-25,0) gc 35 SD 4.0 |
| pan_lin_az-90 | s | (-90,0) | (90,10) gc 170 SD 15.2 | (-90,0) gc 0 SD 0.4 | (-30,0) gc 60 SD 4.7 |
| pan_oal_basic_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| pan_oal_basic_az+30 | s | (30,0) | (12,30) gc 35 SD 4.1 | (45,0) gc 15 SD 2.8 | (15,0) gc 15 SD 3.5 |
| pan_oal_basic_az+60 | s | (60,0) | (20,-10) gc 41 SD 5.8 | (75,0) gc 15 SD 3.2 | (25,0) gc 35 SD 3.8 |
| pan_oal_basic_az+90 | s | (90,0) | (64,-40) gc 46 SD 15.2 | (90,0) gc 0 SD 0.4 | (30,0) gc 60 SD 4.7 |
| pan_oal_basic_az-45 | s | (-45,0) | (-15,-10) gc 31 SD 4.8 | (-65,0) gc 20 SD 3.5 | (-25,0) gc 20 SD 3.3 |
| pan_pw51dm_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| pan_pw51dm_az+15 | s | (15,0) | (10,20) gc 21 SD 4.4 | (45,0) gc 30 SD 4.2 | (15,0) gc 0 SD 3.6 |
| pan_pw51dm_az+30 | s | (30,0) | (64,-40) gc 51 SD 16.5 | (90,0) gc 60 SD 4.7 | (30,0) gc 0 SD 0.4 |
| pan_pw51dm_az+60 | s | (60,0) | (100,-20) gc 44 FB! SD 14.5 | (90,0) gc 30 SD 3.7 | (30,0) gc 30 SD 3.9 |
| pan_pw51dm_az-30 | s | (-30,0) | (90,10) gc 119 SD 16.5 | (-90,0) gc 60 FB! SD 4.7 | (-30,0) gc 0 SD 0.4 |
| pan_dist_az+30 | s | (30,0) | (6,30) gc 38 SD 5.1 | (30,0) gc 0 SD 4.1 | (10,20) gc 28 SD 5.3 |
| pan_dist_az-60 | s | (-60,0) | (-18,30) gc 50 SD 5.5 | (-60,0) gc 0 SD 5.4 | (-20,0) gc 40 SD 5.9 |
| pan_dist_az+0 | s | (0,0) | (-180,30) gc 150 FB! SD 4.9 | (0,0) gc 0 SD 2.9 | (-180,-20) gc 160 FB! SD 4.5 |
| proxy_az+180_el+0 | s | (-180,0) | (-180,-30) gc 30 SD 5.5 | (102,30) gc 80 SD 5.0 | (-180,-20) gc 20 SD 5.6 |
| proxy_az+150_el+0 | s | (150,0) | (-180,-30) gc 41 SD 6.5 | (145,10) gc 11 SD 5.9 | (170,-20) gc 28 SD 6.3 |
| proxy_az+120_el+0 | s | (120,0) | (-175,-20) gc 67 SD 8.9 | (102,30) gc 35 SD 8.0 | (150,10) gc 31 SD 9.5 |
| proxy_az-135_el+0 | s | (-135,0) | (-180,-30) gc 52 SD 7.5 | (-102,30) gc 43 SD 6.9 | (-160,10) gc 27 SD 7.7 |
| proxy_az-150_el+0 | s | (-150,0) | (-180,-30) gc 41 SD 6.5 | (-102,30) gc 55 SD 5.8 | (-170,-20) gc 28 SD 6.2 |
| proxy_az+0_el+50 | s | (0,50) | (0,90) gc 40 SD 3.4 | (0,0) gc 50 SD 6.9 | (0,10) gc 40 SD 5.7 |
| proxy_az+60_el+40 | s | (58,40) | (12,30) gc 38 SD 4.1 | (60,0) gc 40 SD 5.2 | (20,0) gc 53 SD 6.0 |
| proxy_oal_basic_az+180 | s | (-180,0) | (0,90) gc 90 FB! SD 3.3 | (0,0) gc 180 FB! SD 3.2 | (0,10) gc 170 FB! SD 3.7 |
| proxy_oal_basic_az+150 | s | (150,0) | (15,-10) gc 134 FB! SD 5.4 | (65,0) gc 85 FB! SD 6.4 | (20,0) gc 130 FB! SD 4.1 |
| proxy_oal_basic_az-120 | s | (-120,0) | (-58,-40) gc 69 FB! SD 11.5 | (-85,0) gc 35 FB! SD 4.3 | (-30,0) gc 90 FB! SD 5.5 |
| proxy_pw51dm_az+110 | s | (110,0) | (100,-20) gc 22 SD 14.3 | (90,0) gc 20 FB! SD 3.8 | (30,0) gc 80 FB! SD 6.1 |
| proxy_pw51dm_az-110 | s | (-110,0) | (-64,-40) gc 58 FB! SD 14.3 | (-90,0) gc 20 SD 3.8 | (-30,0) gc 80 FB! SD 6.1 |
| proxy_pw51dm_az+145 | s | (145,0) | (10,20) gc 132 FB! SD 4.1 | (45,0) gc 100 FB! SD 4.8 | (15,0) gc 130 FB! SD 4.3 |
| proxy_pw51dm_az+180 | s | (-180,0) | (0,90) gc 90 FB! SD 3.3 | (0,0) gc 180 FB! SD 3.2 | (0,10) gc 170 FB! SD 3.7 |
| bin_az+0_el+0 | s | (0,0) | (0,0) gc 0 SD 0.0 | (0,0) gc 0 SD 3.9 | (0,0) gc 0 SD 3.3 |
| bin_az+30_el+0 | s | (30,0) | (30,0) gc 0 SD 0.0 | (50,0) gc 20 SD 3.9 | (25,0) gc 5 SD 4.3 |
| bin_az+60_el+0 | s | (60,0) | (60,0) gc 0 SD 0.0 | (70,0) gc 10 SD 5.1 | (45,10) gc 18 SD 4.4 |
| bin_az+90_el+0 | s | (90,0) | (90,0) gc 0 SD 0.0 | (90,0) gc 0 SD 3.9 | (102,30) gc 32 SD 6.1 |
| bin_az+120_el+0 | s | (120,0) | (120,0) gc 0 SD 0.0 | (75,10) gc 46 FB! SD 5.2 | (40,10) gc 80 FB! SD 5.5 |
| bin_az+150_el+0 | s | (150,0) | (150,0) gc 0 SD 0.0 | (102,30) gc 55 SD 4.0 | (155,0) gc 5 SD 4.4 |
| bin_az+180_el+0 | s | (-180,0) | (-180,0) gc 0 SD 0.0 | (0,0) gc 180 FB! SD 4.1 | (-180,0) gc 0 SD 3.5 |
| bin_az-30_el+0 | s | (-30,0) | (-30,0) gc 0 SD 0.0 | (-50,0) gc 20 SD 3.9 | (-25,0) gc 5 SD 4.3 |
| bin_az-90_el+0 | s | (-90,0) | (-90,0) gc 0 SD 0.0 | (-90,0) gc 0 SD 4.0 | (-102,30) gc 32 SD 6.1 |
| bin_az-150_el+0 | s | (-150,0) | (-150,0) gc 0 SD 0.0 | (-102,30) gc 55 SD 4.0 | (-155,0) gc 5 SD 4.4 |
| bin_az+0_el+40 | s | (0,40) | (0,40) gc 0 SD 0.0 | (0,30) gc 10 SD 4.1 | (0,30) gc 10 SD 3.5 |
| bin_az+30_el+40 | s | (32,40) | (32,40) gc 0 SD 0.0 | (54,30) gc 20 SD 4.0 | (144,50) gc 72 FB! SD 4.5 |
| bin_az+150_el+40 | s | (148,40) | (148,40) gc 0 SD 0.0 | (122,40) gc 20 SD 3.7 | (130,60) gc 23 SD 4.0 |
| bin_az+180_el+40 | s | (-180,40) | (-180,40) gc 0 SD 0.0 | (0,10) gc 130 FB! SD 4.2 | (0,20) gc 120 FB! SD 3.5 |
| bin_az+0_el-30 | s | (0,-30) | (0,-30) gc 0 SD 0.0 | (0,-30) gc 0 SD 4.3 | (0,-30) gc 0 SD 3.7 |
| bin_az+45_el-30 | s | (42,-30) | (42,-30) gc 0 SD 0.0 | (50,10) gc 41 SD 4.2 | (30,0) gc 32 SD 4.8 |
| bin_az+0_el+90 | s | (0,90) | (0,90) gc 0 SD 0.0 | (0,0) gc 90 SD 4.2 | (0,90) gc 0 SD 3.6 |
| bin_az+90_el+30 | s | (90,30) | (90,30) gc 0 SD 0.0 | (90,30) gc 0 SD 3.8 | (50,10) gc 42 SD 5.7 |
| bin_az-120_el+20 | s | (-120,20) | (-120,20) gc 0 SD 0.0 | (-110,20) gc 9 SD 4.6 | (-130,20) gc 9 SD 4.8 |
| uhj_az+0 | s | (0,0) | (150,80) gc 99 FB! SD 4.1 | (150,80) gc 99 FB! SD 2.6 | (175,-10) gc 169 FB! SD 3.2 |
| uhj_az+45 | s | (45,0) | (18,30) gc 39 SD 4.8 | (55,0) gc 10 SD 2.9 | (20,0) gc 25 SD 3.9 |
| uhj_az+90 | s | (90,0) | (-120,80) gc 99 SD 5.0 | (90,20) gc 20 SD 3.5 | (35,10) gc 56 SD 5.3 |
| uhj_az+135 | s | (135,0) | (-90,80) gc 97 SD 4.5 | (102,30) gc 43 SD 5.3 | (122,40) gc 42 SD 6.3 |
| uhj_az+180 | s | (-180,0) | (-130,60) gc 71 SD 3.3 | (102,30) gc 80 SD 4.6 | (-120,60) gc 76 SD 4.6 |
| uhj_az-90 | s | (-90,0) | (-45,-40) gc 57 SD 5.0 | (-84,30) gc 31 SD 3.2 | (-30,0) gc 60 SD 5.3 |
| uhj_az-135 | s | (-135,0) | (-120,60) gc 61 SD 4.5 | (-116,40) gc 44 SD 4.5 | (-110,60) gc 63 SD 5.6 |
| dpl2_az+30 | s | (30,0) | (64,-40) gc 51 SD 16.5 | (90,0) gc 60 SD 4.7 | (30,0) gc 0 SD 0.4 |
| dpl2_az+0 | s | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 0.1 | (0,10) gc 10 SD 3.2 |
| dpl2_az-30 | s | (-30,0) | (-77,-40) gc 59 SD 16.5 | (-90,0) gc 60 FB! SD 4.7 | (-30,0) gc 0 SD 0.4 |
| dpl2_az+110 | s | (110,0) | (122,40) gc 42 SD 7.5 | (102,30) gc 31 SD 7.4 | (120,50) gc 51 SD 8.4 |
| dpl2_az-110 | s | (-110,0) | (-122,40) gc 42 SD 7.5 | (-102,30) gc 31 SD 7.4 | (-120,50) gc 51 SD 8.4 |
| dpl2_az+180 | s | (-180,0) | (-120,50) gc 71 SD 3.3 | (-102,30) gc 80 SD 4.4 | (122,40) gc 66 SD 3.4 |
| dpl2_az+145 | s | (145,0) | (120,50) gc 54 SD 4.5 | (102,30) gc 51 SD 5.0 | (120,50) gc 54 SD 4.5 |
| dpl1_surround | s | (-180,0) | (120,50) gc 71 SD 4.5 | (102,30) gc 80 SD 3.9 | (122,40) gc 66 SD 4.3 |
| mix_pan45_bin150_amb | pan | (45,0) | (10,20) gc 40 SD 5.0 | (50,0) gc 5 SD 2.4 | (15,0) gc 30 SD 4.5 |
| mix_pan45_bin150_amb | bin | (150,0) | (150,0) gc 0 SD 0.0 | (135,20) gc 25 SD 3.8 | (155,0) gc 5 SD 4.4 |
| mix_pan-30_pan60_amb | panA | (-30,0) | (-6,30) gc 38 SD 4.4 | (0,10) gc 31 SD 6.1 | (-10,0) gc 20 SD 4.2 |
| mix_pan-30_pan60_amb | panB | (60,0) | (15,-10) gc 46 SD 5.1 | (30,10) gc 31 SD 5.2 | (20,0) gc 40 SD 4.3 |
| mix_bin120_bin-60_amb | binA | (120,0) | (120,0) gc 0 SD 0.0 | (85,10) gc 36 FB! SD 4.5 | (40,10) gc 80 FB! SD 5.5 |
| mix_bin120_bin-60_amb | binB | (-60,0) | (-60,0) gc 0 SD 0.0 | (-65,0) gc 5 SD 3.9 | (-45,10) gc 18 SD 4.4 |
| mix_uhj180_pan30_amb | uhj | (-180,0) | (-130,60) gc 71 SD 3.3 | (-120,50) gc 71 SD 4.2 | (-120,60) gc 76 SD 4.6 |
| mix_uhj180_pan30_amb | pan | (30,0) | (6,30) gc 38 SD 4.4 | (132,-30) gc 100 FB! SD 4.0 | (10,0) gc 20 SD 4.2 |
| mix_bursts_bin160_over_pan0 | bursts | (160,0) | (160,0) gc 0 SD 0.0 | (150,10) gc 14 SD 3.1 | (160,0) gc 0 SD 3.9 |
| mix_bursts_bin160_over_pan0 | steady | (0,0) | (0,90) gc 90 SD 4.1 | (0,0) gc 0 SD 2.1 | (0,10) gc 10 SD 3.2 |
| mix_pan-60_dpl2rear_amb | pan | (-60,0) | (-15,-10) gc 46 SD 5.1 | (-90,20) gc 36 FB! SD 6.1 | (-20,0) gc 40 SD 4.3 |
| mix_pan-60_dpl2rear_amb | dpl2 | (110,0) | (122,40) gc 42 SD 7.5 | (102,30) gc 31 SD 7.2 | (120,50) gc 51 SD 8.4 |
| move_pan_sweep | s | moving | gc 53 (max 90) FB 0.00 SD 5.4 | gc 1 (max 4) FB 0.00 SD 1.4 | gc 30 (max 56) FB 0.00 SD 4.3 |
| move_bin_circle | s | moving | gc 1 (max 3) FB 0.00 SD 2.3 | gc 33 (max 149) FB 0.20 SD 4.1 | gc 21 (max 72) FB 0.10 SD 5.0 |
| move_bin_front_back_left | s | moving | gc 1 (max 3) FB 0.00 SD 0.7 | gc 20 (max 52) FB 0.15 SD 4.4 | gc 34 (max 89) FB 0.25 SD 5.3 |
| move_uhj_circle | s | moving | gc 70 (max 116) FB 0.10 SD 4.8 | gc 41 (max 149) FB 0.10 SD 4.3 | gc 46 (max 89) FB 0.05 SD 5.0 |
